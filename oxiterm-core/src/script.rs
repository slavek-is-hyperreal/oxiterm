//! Page-scoped `<script lang="oxs">` runtime controller for OxiUI.
//!
//! Bridges THTML pages to OxiScript via `host:ui@1` (and optional `host:log@1`):
//! - compiles `<script lang="oxs">` via `oxiscript-lower` with an in-memory source-hash cache,
//! - instantiates via `oxiscript-runtime` granting ONLY capabilities requested by `main` and
//!   allowed by the page (never ambient authority, never `_`-prefixed keys, never cross-page state),
//! - drives `on_action` / `@host export` action handlers and `oxi_tick` / host timers,
//! - supports atomic instance-swap hot reload preserving host-managed page state while keeping
//!   the old instance alive if a new revision fails,
//! - injects clear diagnostic banner nodes onto the page on compile errors or runtime traps.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Arc, OnceLock};

use oxiscript_abi::idl::{self, IdlFn, Interface, STATUS_DENIED};
use oxiscript_abi::target::Target;
use oxiscript_check::{NoLoader, RustPolicy};
use oxiscript_lower::{compile_program, CompileOutput, Diagnostics, Options};
use oxiscript_runtime::{
    caps::canvas::{CanvasHandle, CanvasProvider},
    caps::log::{LogLimits, LogLine, LogProvider, LogSink},
    CallbackEvent, Capability, CapabilityProvider, Grants, HandleTable, Host, HostError,
    HostOptions, Limits, Runtime, Value,
};
use oxiscript_syntax::LineIndex;
use oxiterm_proto::dom::{Node, NodeId, NodeTag};
use oxiterm_proto::style::{AnsiColor, BorderChars, BorderStyle, FlexDirection, FontWeight, Rect, WrapMode};
use oxiterm_renderer::document::{ScriptTag, THTMLDocument};
use parking_lot::Mutex;

use crate::page_source::{PageRef, PageSource};
use crate::script_net::{HttpIn, HttpInstState, HttpLimits, HttpOut, HttpPolicy, HttpProvider, StorageBackend, StorageProvider};
use crate::state::{KeyWriter, StateManager, StateValue};

pub const STATUS_NOT_SET: i32 = 16;
/// A page canvas asks for a frame every this many milliseconds (about 30 per second).
pub const CANVAS_FRAME_MS: i64 = 33;
pub const STATUS_TYPE_MISMATCH: i32 = 17;
pub const STATUS_LIMIT: i32 = 18;

const MAX_CACHE_ENTRIES: usize = 64;
const MAX_KEYS_PER_PAGE: usize = 256;
const MAX_KEY_LEN: usize = 256;
const MAX_STR_LEN: usize = 16 * 1024;
const MAX_PAGE_STATE_BYTES: usize = 64 * 1024;
const MAX_TIMERS: usize = 64;
const MAX_ACTIONS: usize = 64;
const MAX_CHANGE_WATCHERS: usize = 64;
const MAX_ACTION_LEN: usize = 128;
const MAX_PENDING_RELEASES: usize = 256;
const MAX_PENDING_ACTIONS: usize = 256;
const MAX_CLOSURE_HANDLES: usize = 512;
/// Browser-style minimum delay (ms) enforced on nested `set_timeout` re-arms and `oxi_tick`
/// returns so a zero/tiny self-re-arming timer cannot pin the session event loop.
const MIN_NESTED_TIMEOUT_MS: i64 = 4;
const MAX_PUMP_FUEL_PER_TURN: u64 = 30_000_000;
const MAX_CALLBACKS_PER_TURN: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageKvVal {
    Int(i64),
    Bool(bool),
    Str(String),
}

impl PageKvVal {
    fn byte_len(&self) -> usize {
        match self {
            PageKvVal::Int(_) => 8,
            PageKvVal::Bool(_) => 1,
            PageKvVal::Str(s) => s.len(),
        }
    }

    fn to_state_value(&self) -> StateValue {
        match self {
            PageKvVal::Int(i) => StateValue::Int(*i),
            PageKvVal::Bool(b) => StateValue::Bool(*b),
            PageKvVal::Str(s) => StateValue::Str(s.clone()),
        }
    }

    fn from_state_value(v: &StateValue) -> Option<Self> {
        match v {
            StateValue::Int(i) => Some(PageKvVal::Int(*i)),
            StateValue::Bool(b) => Some(PageKvVal::Bool(*b)),
            StateValue::Str(s) => Some(PageKvVal::Str(s.clone())),
            StateValue::List(_) => None,
        }
    }
}

#[derive(Clone, Default)]
struct PageKv {
    values: BTreeMap<String, PageKvVal>,
    bytes: usize,
    dirty_keys: BTreeSet<String>,
    script_written: BTreeSet<String>,
}

#[derive(Default)]
struct UiStoreInner {
    pages: HashMap<String, PageKv>,
}

/// Page-scoped state store that outlives hot reloads and isolates each page.
#[derive(Default)]
pub struct PageStateStore {
    inner: Mutex<UiStoreInner>,
}

impl PageStateStore {
    pub fn get(&self, page_id: &str, key: &str) -> Option<PageKvVal> {
        let g = self.inner.lock();
        g.pages
            .get(page_id)
            .and_then(|p| p.values.get(key))
            .cloned()
    }

    pub fn set(&self, page_id: &str, key: &str, val: PageKvVal) -> Result<(), i32> {
        if !is_valid_script_key(key) {
            return Err(STATUS_DENIED);
        }
        if let PageKvVal::Str(s) = &val {
            if s.len() > MAX_STR_LEN {
                return Err(STATUS_LIMIT);
            }
        }
        let mut g = self.inner.lock();
        let page = g.pages.entry(page_id.to_string()).or_default();
        let old = page.values.get(key).map(PageKvVal::byte_len);
        let old_total = old.map_or(0, |o| o + key.len());
        let new_bytes = page
            .bytes
            .saturating_sub(old_total)
            .saturating_add(val.byte_len() + key.len());
        if (old.is_none() && page.values.len() >= MAX_KEYS_PER_PAGE)
            || new_bytes > MAX_PAGE_STATE_BYTES
        {
            return Err(STATUS_LIMIT);
        }
        page.bytes = new_bytes;
        page.values.insert(key.to_string(), val);
        page.dirty_keys.insert(key.to_string());
        page.script_written.insert(key.to_string());
        Ok(())
    }

    fn snapshot_page(&self, page_id: &str) -> Option<PageKv> {
        self.inner.lock().pages.get(page_id).cloned()
    }

    fn restore_page_snapshot(&self, page_id: &str, snap: Option<PageKv>) {
        let mut g = self.inner.lock();
        match snap {
            Some(kv) => {
                g.pages.insert(page_id.to_string(), kv);
            }
            None => {
                g.pages.remove(page_id);
            }
        }
    }

    fn seed_from_external_if_not_dirty(&self, page_id: &str, key: &str, val: &PageKvVal) {
        if !is_valid_script_key(key) {
            return;
        }
        let mut g = self.inner.lock();
        let page = g.pages.entry(page_id.to_string()).or_default();
        if page.dirty_keys.contains(key) || page.values.get(key) == Some(val) {
            return;
        }
        if let PageKvVal::Str(s) = val {
            if s.len() > MAX_STR_LEN {
                return;
            }
        }
        let old = page.values.get(key).map(|v| v.byte_len() + key.len()).unwrap_or(0);
        let new_b = page
            .bytes
            .saturating_sub(old)
            .saturating_add(val.byte_len() + key.len());
        if (page.values.contains_key(key) || page.values.len() < MAX_KEYS_PER_PAGE)
            && new_b <= MAX_PAGE_STATE_BYTES
        {
            page.bytes = new_b;
            page.values.insert(key.to_string(), val.clone());
            page.script_written.remove(key);
        }
    }

    /// Mirrors ONLY the explicit `visible_keys` from `mgr` into the page's store without marking
    /// them script-dirty. Returns the sorted list of keys whose value changed relative to the
    /// script's store.
    pub fn mirror_visible_from_state_manager(
        &self,
        page_id: &str,
        mgr: &StateManager,
        visible_keys: &BTreeSet<String>,
    ) -> Vec<String> {
        let mut g = self.inner.lock();
        let page = g.pages.entry(page_id.to_string()).or_default();
        let mut changed = Vec::new();
        for key in visible_keys {
            if !is_valid_script_key(key) {
                continue;
            }
            if let Some(sv) = mgr.get(key) {
                if let Some(kv) = PageKvVal::from_state_value(sv) {
                    if let PageKvVal::Str(s) = &kv {
                        if s.len() > MAX_STR_LEN {
                            continue;
                        }
                    }
                    if page.values.get(key) != Some(&kv) {
                        let old = page.values.get(key).map(|v| v.byte_len() + key.len()).unwrap_or(0);
                        let new_b = page
                            .bytes
                            .saturating_sub(old)
                            .saturating_add(kv.byte_len() + key.len());
                        if (page.values.contains_key(key) || page.values.len() < MAX_KEYS_PER_PAGE)
                            && new_b <= MAX_PAGE_STATE_BYTES
                        {
                            page.bytes = new_b;
                            page.values.insert(key.clone(), kv);
                            page.dirty_keys.remove(key);
                            page.script_written.remove(key);
                            changed.push(key.clone());
                        }
                    }
                }
            }
        }
        changed
    }

    /// Flushes only keys dirtied by the script during the current turn into `mgr`, avoiding
    /// clobbering untouched keys updated by the App Server or `event-htmx`.
    pub fn sync_dirty_to_state_manager(
        &self,
        page_id: &str,
        mgr: &mut StateManager,
        active_keys: &mut HashSet<String>,
    ) -> bool {
        let mut g = self.inner.lock();
        let Some(page) = g.pages.get_mut(page_id) else {
            return false;
        };
        let dirty = std::mem::take(&mut page.dirty_keys);
        let mut changed = !dirty.is_empty();
        for k in dirty {
            if let Some(v) = page.values.get(&k) {
                let sv = v.to_state_value();
                if mgr.get(&k) != Some(&sv) {
                    changed = true;
                }
                mgr.set_from_script(k.clone(), sv);
                active_keys.insert(k);
            }
        }
        changed
    }

    /// Drops script ownership of `key` for `page_id` when an external writer takes over `key`.
    pub fn disown_script_key(&self, page_id: &str, key: &str) {
        let mut g = self.inner.lock();
        if let Some(page) = g.pages.get_mut(page_id) {
            page.script_written.remove(key);
            page.dirty_keys.remove(key);
        }
    }

    /// Restores script-owned keys for `page_id` into `mgr` on page navigation, skipping any key
    /// whose current value in `mgr` was written externally (e.g. by the App Server).
    pub fn restore_page_to_state_manager(
        &self,
        page_id: &str,
        mgr: &mut StateManager,
        active_keys: &mut HashSet<String>,
    ) -> bool {
        let mut g = self.inner.lock();
        let Some(page) = g.pages.get_mut(page_id) else {
            return false;
        };
        page.dirty_keys.clear();
        let mut changed = false;
        let mut disown = Vec::new();
        for k in &page.script_written {
            if mgr.last_writer(k) == Some(KeyWriter::External) && mgr.get(k).is_some() {
                disown.push(k.clone());
                continue;
            }
            if let Some(v) = page.values.get(k) {
                let sv = v.to_state_value();
                if mgr.get(k) != Some(&sv) {
                    changed = true;
                }
                mgr.set_from_script(k.clone(), sv);
                active_keys.insert(k.clone());
            }
        }
        for k in disown {
            page.script_written.remove(&k);
        }
        changed
    }

    pub fn take_dirty(&self, page_id: &str) -> bool {
        let mut g = self.inner.lock();
        g.pages
            .get_mut(page_id)
            .map(|p| !std::mem::take(&mut p.dirty_keys).is_empty())
            .unwrap_or(false)
    }
}

fn is_valid_script_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= MAX_KEY_LEN && !key.starts_with('_')
}

#[derive(Clone, Copy, Debug)]
struct TimerEntry {
    due_ms: i64,
    interval_ms: Option<i64>,
    closure_handle: u32,
    seq: u64,
    nesting: u32,
    enqueued: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum EventOrigin {
    Action,
    Change(String),
    Timer { timer_handle: u32, one_shot: bool },
}

struct QueuedUiEvent {
    callback: &'static str,
    closure_handle: u32,
    args: Vec<Value>,
    origin: EventOrigin,
}

/// Live `host:ui@1` instance state, dropped atomically on reload or instance teardown.
pub struct UiInstanceState {
    now_ms: i64,
    next_seq: u64,
    closures: HandleTable<u32>,
    actions: BTreeMap<String, u32>,
    change_watchers: BTreeMap<String, u32>,
    declared_keys: BTreeSet<String>,
    page_allowed_keys: Option<BTreeSet<String>>,
    host_snapshot: BTreeMap<String, PageKvVal>,
    timers: HandleTable<TimerEntry>,
    pending_actions: VecDeque<QueuedUiEvent>,
    pending_changes: VecDeque<QueuedUiEvent>,
    pending_timers: VecDeque<QueuedUiEvent>,
    releases: VecDeque<u32>,
    allow_tick_events: bool,
    current_timer_nesting: u32,
    render_requested: bool,
    dropped_callbacks: u64,
    action_queue_error: Option<String>,
}

impl UiInstanceState {
    fn new(
        now_ms: i64,
        seed: u64,
        page_allowed_keys: Option<BTreeSet<String>>,
        host_snapshot: BTreeMap<String, PageKvVal>,
    ) -> Self {
        Self {
            now_ms,
            next_seq: 0,
            closures: HandleTable::new(MAX_CLOSURE_HANDLES, seed ^ 0x9E37_79B9_7F4A_7C15),
            actions: BTreeMap::new(),
            change_watchers: BTreeMap::new(),
            declared_keys: BTreeSet::new(),
            page_allowed_keys,
            host_snapshot,
            timers: HandleTable::new(MAX_TIMERS, seed),
            pending_actions: VecDeque::new(),
            pending_changes: VecDeque::new(),
            pending_timers: VecDeque::new(),
            releases: VecDeque::new(),
            allow_tick_events: false,
            current_timer_nesting: 0,
            render_requested: false,
            dropped_callbacks: 0,
            action_queue_error: None,
        }
    }

    fn visible_keys(&self) -> BTreeSet<String> {
        let mut keys = self.declared_keys.clone();
        if let Some(allowed) = &self.page_allowed_keys {
            keys.extend(allowed.iter().cloned());
        }
        keys
    }

    fn key_is_allowed(&self, key: &str) -> bool {
        is_valid_script_key(key)
            && self
                .page_allowed_keys
                .as_ref()
                .is_none_or(|allowed| allowed.contains(key))
    }

    /// Purges all queued events referencing `closure_handle` and invalidates the generation-tagged
    /// closure handle before queuing its guest pointer for `oxi_release`.
    fn invalidate_and_release_closure(&mut self, closure_handle: u32) -> Result<(), HostError> {
        self.pending_actions
            .retain(|q| q.closure_handle != closure_handle);
        self.pending_changes
            .retain(|q| q.closure_handle != closure_handle);
        self.pending_timers
            .retain(|q| q.closure_handle != closure_handle);
        if let Some(ptr) = self.closures.remove(closure_handle) {
            UiCap::push_release(self, ptr)?;
        }
        Ok(())
    }

    fn queue_action(&mut self, action: &str) -> bool {
        let Some(&closure_handle) = self.actions.get(action) else {
            return false;
        };
        if self.pending_actions.len() >= MAX_PENDING_ACTIONS {
            self.dropped_callbacks += 1;
            tracing::warn!(
                action = %action,
                dropped = self.dropped_callbacks,
                "host:ui: action queue full; action refused"
            );
            self.action_queue_error = Some(format!(
                "action `{action}` refused: action queue full ({MAX_PENDING_ACTIONS} pending)"
            ));
            return true;
        }
        self.pending_actions.push_back(QueuedUiEvent {
            callback: "OnAction",
            closure_handle,
            args: vec![Value::Str(action.to_string())],
            origin: EventOrigin::Action,
        });
        true
    }

    fn queue_change(&mut self, key: &str) -> bool {
        let Some(&closure_handle) = self.change_watchers.get(key) else {
            return false;
        };
        let already_pending = self
            .pending_changes
            .iter()
            .any(|q| matches!(&q.origin, EventOrigin::Change(k) if k == key));
        if already_pending {
            return true;
        }
        if self.pending_changes.len() >= MAX_CHANGE_WATCHERS {
            self.dropped_callbacks += 1;
            tracing::warn!(key = %key, "host:ui: change watcher queue full");
            return true;
        }
        self.pending_changes.push_back(QueuedUiEvent {
            callback: "OnChange",
            closure_handle,
            args: vec![Value::Str(key.to_string())],
            origin: EventOrigin::Change(key.to_string()),
        });
        true
    }

    fn advance_timers(&mut self, now_ms: i64) -> usize {
        self.now_ms = now_ms;
        let mut due: Vec<(i64, u64, u32)> = Vec::new();
        for (h, entry) in self.timers.iter() {
            if entry.due_ms <= now_ms {
                due.push((entry.due_ms, entry.seq, h));
            }
        }
        due.sort_unstable();
        let mut fired = 0usize;
        for (_due_ms, _seq, h) in due {
            let Some(entry) = self.timers.get(h).copied() else {
                continue;
            };
            if let Some(period) = entry.interval_ms {
                let period = period.max(1);
                let skipped = now_ms.saturating_sub(entry.due_ms) / period + 1;
                let next = entry.due_ms.saturating_add(skipped.saturating_mul(period));
                if let Some(e) = self.timers.get_mut(h) {
                    e.due_ms = next;
                    e.enqueued = true;
                }
                if entry.enqueued {
                    // Coalesce overdue interval ticks: update the pending event's timestamp.
                    if let Some(q) = self.pending_timers.iter_mut().find(|q| {
                        matches!(q.origin, EventOrigin::Timer { timer_handle, .. } if timer_handle == h)
                    }) {
                        if let Some(arg) = q.args.get_mut(1) {
                            *arg = Value::I64(now_ms);
                        }
                    }
                } else {
                    self.pending_timers.push_back(QueuedUiEvent {
                        callback: "OnTimer",
                        closure_handle: entry.closure_handle,
                        args: vec![Value::I32(h as i32), Value::I64(now_ms)],
                        origin: EventOrigin::Timer {
                            timer_handle: h,
                            one_shot: false,
                        },
                    });
                }
                fired += 1;
            } else if !entry.enqueued {
                if let Some(e) = self.timers.get_mut(h) {
                    e.enqueued = true;
                }
                // Keep one-shot timer in `self.timers` until `take_events` pops it so an earlier
                // callback in the same tick can still `cancel_timer(h)`.
                self.pending_timers.push_back(QueuedUiEvent {
                    callback: "OnTimer",
                    closure_handle: entry.closure_handle,
                    args: vec![Value::I32(h as i32), Value::I64(now_ms)],
                    origin: EventOrigin::Timer {
                        timer_handle: h,
                        one_shot: true,
                    },
                });
                fired += 1;
            }
        }
        fired
    }

    fn next_deadline_ms(&self) -> Option<i64> {
        self.timers.iter().map(|(_, t)| t.due_ms).min()
    }

    fn take_render_requested(&mut self) -> bool {
        std::mem::take(&mut self.render_requested)
    }

    fn has_pending_releases(&self) -> bool {
        !self.releases.is_empty()
    }

    fn has_pending_action_or_release(&self) -> bool {
        !self.pending_actions.is_empty() || !self.releases.is_empty()
    }

    fn has_pending_work(&self) -> bool {
        !self.pending_actions.is_empty()
            || !self.pending_changes.is_empty()
            || !self.pending_timers.is_empty()
            || !self.releases.is_empty()
    }
}

struct UiProvider {
    interface: Interface,
    store: Arc<PageStateStore>,
    current_now_ms: Arc<Mutex<i64>>,
    next_allowed_keys: Mutex<Option<BTreeSet<String>>>,
    next_snapshot: Mutex<BTreeMap<String, PageKvVal>>,
    pending_instance: Mutex<Option<Arc<Mutex<UiInstanceState>>>>,
}

impl UiProvider {
    fn new(interface: Interface, store: Arc<PageStateStore>, now_ms: i64) -> Arc<Self> {
        Arc::new(Self {
            interface,
            store,
            current_now_ms: Arc::new(Mutex::new(now_ms)),
            next_allowed_keys: Mutex::new(None),
            next_snapshot: Mutex::new(BTreeMap::new()),
            pending_instance: Mutex::new(None),
        })
    }

    fn prepare_next(
        &self,
        allowed_keys: Option<BTreeSet<String>>,
        snapshot: BTreeMap<String, PageKvVal>,
    ) {
        *self.next_allowed_keys.lock() = allowed_keys;
        *self.next_snapshot.lock() = snapshot;
    }

    fn clear_pending(&self) {
        *self.pending_instance.lock() = None;
    }

    fn take_pending(&self) -> Option<Arc<Mutex<UiInstanceState>>> {
        self.pending_instance.lock().take()
    }

    fn set_now_ms(&self, now_ms: i64) {
        *self.current_now_ms.lock() = now_ms;
    }
}

impl CapabilityProvider for UiProvider {
    fn interface(&self) -> &Interface {
        &self.interface
    }

    fn instantiate(&self, ctx: &oxiscript_runtime::capability::InstanceCtx) -> Box<dyn Capability> {
        let now_ms = *self.current_now_ms.lock();
        let allowed = self.next_allowed_keys.lock().clone();
        let snapshot = self.next_snapshot.lock().clone();
        let inst = Arc::new(Mutex::new(UiInstanceState::new(
            now_ms,
            ctx.seed,
            allowed,
            snapshot,
        )));
        *self.pending_instance.lock() = Some(Arc::clone(&inst));
        Box::new(UiCap {
            ns: ctx.namespace.clone(),
            store: Arc::clone(&self.store),
            inst,
        })
    }
}

struct UiCap {
    ns: String,
    store: Arc<PageStateStore>,
    inst: Arc<Mutex<UiInstanceState>>,
}

impl UiCap {
    fn push_release(inst: &mut UiInstanceState, closure: u32) -> Result<(), HostError> {
        if inst.releases.len() >= MAX_PENDING_RELEASES {
            return Err(HostError::QueueFull(format!(
                "more than {MAX_PENDING_RELEASES} UI closures waiting for release"
            )));
        }
        inst.releases.push_back(closure);
        Ok(())
    }

    fn str_arg(args: &[Value], idx: usize) -> Result<String, HostError> {
        match args.get(idx) {
            Some(Value::Str(s)) => Ok(s.clone()),
            _ => Err(HostError::Trap("ui: expected str argument".to_string())),
        }
    }

    fn i32_arg(args: &[Value], idx: usize) -> Result<i32, HostError> {
        match args.get(idx) {
            Some(Value::I32(v)) => Ok(*v),
            _ => Err(HostError::Trap("ui: expected i32 argument".to_string())),
        }
    }

    fn i64_arg(args: &[Value], idx: usize) -> Result<i64, HostError> {
        match args.get(idx) {
            Some(Value::I64(v)) => Ok(*v),
            _ => Err(HostError::Trap("ui: expected i64 argument".to_string())),
        }
    }
}

impl Capability for UiCap {
    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError> {
        match func.name.as_str() {
            "get_i64" | "get_bool" | "get_str" => {
                let key = Self::str_arg(args, 0)?;
                if !self.inst.lock().key_is_allowed(&key) {
                    tracing::warn!(page = %self.ns, key = %key, "host:ui: denied script read outside state-keys");
                    return Err(HostError::Denied);
                }
                match (func.name.as_str(), self.store.get(&self.ns, &key)) {
                    (_, None) => Err(HostError::Status(STATUS_NOT_SET)),
                    ("get_i64", Some(PageKvVal::Int(v))) => Ok(Some(Value::I64(v))),
                    ("get_bool", Some(PageKvVal::Bool(v))) => Ok(Some(Value::I32(i32::from(v)))),
                    ("get_str", Some(PageKvVal::Str(v))) => Ok(Some(Value::Str(v))),
                    _ => Err(HostError::Status(STATUS_TYPE_MISMATCH)),
                }
            }
            "set_i64" | "set_bool" | "set_str" => {
                let key = Self::str_arg(args, 0)?;
                if !self.inst.lock().key_is_allowed(&key) {
                    tracing::warn!(page = %self.ns, key = %key, "host:ui: denied script write outside state-keys");
                    return Err(HostError::Denied);
                }
                let val = match func.name.as_str() {
                    "set_i64" => PageKvVal::Int(Self::i64_arg(args, 1)?),
                    "set_bool" => PageKvVal::Bool(Self::i32_arg(args, 1)? != 0),
                    "set_str" => PageKvVal::Str(Self::str_arg(args, 1)?),
                    _ => unreachable!(),
                };
                self.store.set(&self.ns, &key, val).map_err(|s| {
                    if s == STATUS_DENIED {
                        HostError::Denied
                    } else {
                        HostError::Status(s)
                    }
                })?;
                Ok(None)
            }
            "request_render" => {
                self.inst.lock().render_requested = true;
                Ok(None)
            }
            "on_action" => {
                let action = Self::str_arg(args, 0)?;
                let closure = Self::i32_arg(args, 1)? as u32;
                let mut inst = self.inst.lock();
                if action.is_empty() || action.len() > MAX_ACTION_LEN {
                    Self::push_release(&mut inst, closure)?;
                    return Err(HostError::Denied);
                }
                if !inst.actions.contains_key(&action) && inst.actions.len() >= MAX_ACTIONS {
                    Self::push_release(&mut inst, closure)?;
                    return Err(HostError::Status(STATUS_LIMIT));
                }
                let Some(handle) = inst.closures.insert(closure) else {
                    Self::push_release(&mut inst, closure)?;
                    return Err(HostError::Status(STATUS_LIMIT));
                };
                if let Some(old_handle) = inst.actions.insert(action, handle) {
                    inst.invalidate_and_release_closure(old_handle)?;
                }
                Ok(None)
            }
            "watch" => {
                let key = Self::str_arg(args, 0)?;
                let mut inst = self.inst.lock();
                if !inst.key_is_allowed(&key) {
                    return Err(HostError::Denied);
                }
                if !inst.declared_keys.contains(&key)
                    && inst.declared_keys.len() >= MAX_KEYS_PER_PAGE
                {
                    return Err(HostError::Status(STATUS_LIMIT));
                }
                inst.declared_keys.insert(key.clone());
                if let Some(val) = inst.host_snapshot.get(&key) {
                    self.store.seed_from_external_if_not_dirty(&self.ns, &key, val);
                }
                Ok(None)
            }
            "on_change" => {
                let key = Self::str_arg(args, 0)?;
                let closure = Self::i32_arg(args, 1)? as u32;
                let mut inst = self.inst.lock();
                if !inst.key_is_allowed(&key) {
                    Self::push_release(&mut inst, closure)?;
                    return Err(HostError::Denied);
                }
                let replacing = inst.change_watchers.contains_key(&key);
                if !replacing {
                    if inst.change_watchers.len() >= MAX_CHANGE_WATCHERS
                        || (!inst.declared_keys.contains(&key)
                            && inst.declared_keys.len() >= MAX_KEYS_PER_PAGE)
                    {
                        Self::push_release(&mut inst, closure)?;
                        return Err(HostError::Status(STATUS_LIMIT));
                    }
                }
                let Some(handle) = inst.closures.insert(closure) else {
                    Self::push_release(&mut inst, closure)?;
                    return Err(HostError::Status(STATUS_LIMIT));
                };
                if let Some(old_handle) = inst.change_watchers.insert(key.clone(), handle) {
                    inst.invalidate_and_release_closure(old_handle)?;
                }
                inst.declared_keys.insert(key.clone());
                if let Some(val) = inst.host_snapshot.get(&key) {
                    self.store.seed_from_external_if_not_dirty(&self.ns, &key, val);
                }
                Ok(None)
            }
            "set_timeout" | "set_interval" => {
                let repeating = func.name == "set_interval";
                let ms_raw = Self::i32_arg(args, 0)? as u32;
                let closure = Self::i32_arg(args, 1)? as u32;
                let mut inst = self.inst.lock();
                if repeating && ms_raw == 0 {
                    Self::push_release(&mut inst, closure)?;
                    return Err(HostError::Denied);
                }
                if inst.timers.len() >= MAX_TIMERS {
                    Self::push_release(&mut inst, closure)?;
                    return Err(HostError::Status(STATUS_LIMIT));
                }
                let Some(closure_handle) = inst.closures.insert(closure) else {
                    Self::push_release(&mut inst, closure)?;
                    return Err(HostError::Status(STATUS_LIMIT));
                };
                inst.next_seq = inst.next_seq.wrapping_add(1);
                let seq = inst.next_seq;
                let nesting = inst.current_timer_nesting;
                let delay_ms = if !repeating && nesting >= 1 {
                    i64::from(ms_raw).max(MIN_NESTED_TIMEOUT_MS)
                } else if repeating {
                    i64::from(ms_raw).max(1)
                } else {
                    i64::from(ms_raw)
                };
                let due_ms = inst.now_ms.saturating_add(delay_ms);
                let entry = TimerEntry {
                    due_ms,
                    interval_ms: repeating.then_some(delay_ms),
                    closure_handle,
                    seq,
                    nesting,
                    enqueued: false,
                };
                match inst.timers.insert(entry) {
                    Some(handle) => Ok(Some(Value::I32(handle as i32))),
                    None => {
                        inst.invalidate_and_release_closure(closure_handle)?;
                        Err(HostError::Status(STATUS_LIMIT))
                    }
                }
            }
            "cancel_timer" => {
                let handle = Self::i32_arg(args, 0)? as u32;
                let mut inst = self.inst.lock();
                match inst.timers.remove(handle) {
                    Some(entry) => {
                        inst.invalidate_and_release_closure(entry.closure_handle)?;
                        Ok(None)
                    }
                    None => Err(HostError::Denied),
                }
            }
            other => Err(HostError::Trap(format!("ui: unexpected call `{other}`"))),
        }
    }

    fn take_events(&mut self, max: usize) -> Vec<CallbackEvent> {
        let mut inst = self.inst.lock();
        // Drain pending releases in their own Runtime::pump() turn before taking new events, and
        // take at most one event per pump so cancellations / re-registrations during a callback
        // immediately suppress subsequent events in the same tick (BA-S1-02 / BA-S1-08).
        if max == 0 || !inst.releases.is_empty() {
            return Vec::new();
        }
        loop {
            let next_ev = if let Some(ev) = inst.pending_actions.pop_front() {
                Some(ev)
            } else if inst.allow_tick_events {
                if let Some(ev) = inst.pending_changes.pop_front() {
                    Some(ev)
                } else {
                    inst.pending_timers.pop_front()
                }
            } else {
                None
            };
            let Some(q) = next_ev else {
                return Vec::new();
            };
            let Some(&closure_ptr) = inst.closures.get(q.closure_handle) else {
                continue;
            };
            match q.origin {
                EventOrigin::Action | EventOrigin::Change(_) => {
                    inst.current_timer_nesting = 0;
                }
                EventOrigin::Timer {
                    timer_handle,
                    one_shot,
                } => {
                    let (matched, nesting) = match inst.timers.get_mut(timer_handle) {
                        Some(entry) if entry.closure_handle == q.closure_handle => {
                            let nesting = entry.nesting;
                            if !one_shot {
                                entry.enqueued = false;
                            }
                            (true, nesting)
                        }
                        _ => (false, 0),
                    };
                    if !matched {
                        continue;
                    }
                    inst.current_timer_nesting = nesting.saturating_add(1);
                    if one_shot {
                        inst.timers.remove(timer_handle);
                        if let Some(ptr) = inst.closures.remove(q.closure_handle) {
                            // Runs in the NEXT pump after `deliver` finishes.
                            let _ = Self::push_release(&mut inst, ptr);
                        }
                    }
                }
            }
            return vec![CallbackEvent {
                callback: q.callback.to_string(),
                closure: closure_ptr,
                args: q.args,
            }];
        }
    }

    fn take_releases(&mut self, max: usize) -> Vec<u32> {
        let mut inst = self.inst.lock();
        let n = max.min(inst.releases.len());
        inst.releases.drain(..n).collect()
    }
}

#[derive(Clone)]
struct CachedModule {
    wasm: Vec<u8>,
    needs: Vec<String>,
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn compile_cache() -> &'static Mutex<HashMap<u64, Vec<(String, CachedModule)>>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Vec<(String, CachedModule)>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `[ui, log, storage, http, canvas]`: the first is the page's `host:ui@1`.
fn builtin_page_interfaces() -> Vec<Interface> {
    let mut v = idl::parse(idl::UI_IDL).expect("built-in UI IDL is valid");
    v.extend(idl::parse(idl::EXAMPLE_LOG_IDL).expect("built-in Log IDL is valid"));
    v.extend(idl::parse(idl::STORAGE_IDL).expect("built-in Storage IDL is valid"));
    v.extend(idl::parse(idl::HTTP_IDL).expect("built-in Http IDL is valid"));
    v.extend(idl::parse(idl::CANVAS_IDL).expect("built-in Canvas IDL is valid"));
    v
}

/// A string that tells two opt-in policies apart (part of the compile cache key: the same source compiled under
/// another policy is another module, never a cache hit; 8.N slice 2).
fn rust_policy_fingerprint(p: &RustPolicy) -> String {
    if p.deny_reason.is_some() {
        return "deny".to_string();
    }
    let mut c: Vec<&str> = p.crates.iter().map(|c| RustPolicy::norm(c)).collect();
    c.sort_unstable();
    c.dedup();
    // length-prefixed, so no crate text (whatever a caller of `PageScriptController` passes) can run into the source
    // that follows the key's NUL (N2-03)
    let parts: Vec<String> = c.iter().map(|n| format!("{}:{n}", n.len())).collect();
    format!("allow:{}", parts.join(","))
}

fn compile_cached(src: &str, rust: &RustPolicy) -> Result<CachedModule, String> {
    // the cache key is the opt-in policy plus the source: page A (opted in) must not hand its module to page B
    // (same inline script, no opt-in)
    let key = format!("{}\u{0}{src}", rust_policy_fingerprint(rust));
    let hash = fnv1a_64(key.as_bytes());
    {
        let cache = compile_cache().lock();
        if let Some(bucket) = cache.get(&hash) {
            if let Some((_, m)) = bucket.iter().find(|(s, _)| *s == key) {
                return Ok(m.clone());
            }
        }
    }

    let interfaces = builtin_page_interfaces();
    let opts = Options {
        target: Target::Device,
        rust: rust.clone(),
        ..Options::default()
    };
    let out: CompileOutput = compile_program("", src, &mut NoLoader, &interfaces, &opts)
        .map_err(|diags| format_compile_diagnostics(src, &diags))?;
    let module = CachedModule {
        wasm: out.wasm,
        needs: out
            .needs
            .iter()
            .map(|n| format!("{}@{}", n.module, n.version))
            .collect(),
    };

    let mut cache = compile_cache().lock();
    let total: usize = cache.values().map(Vec::len).sum();
    if total >= MAX_CACHE_ENTRIES {
        cache.clear();
    }
    cache
        .entry(hash)
        .or_default()
        .push((key, module.clone()));
    Ok(module)
}

fn format_compile_diagnostics(src: &str, diags: &Diagnostics) -> String {
    let li = LineIndex::new(src);
    let mut lines = Vec::new();
    for d in &diags.0 {
        if let Some(span) = d.span {
            let (line, col) = li.line_col(src, span.lo);
            lines.push(format!("{}: {} (line {}, col {})", d.code, d.message, line, col));
        } else {
            lines.push(format!("{}: {}", d.code, d.message));
        }
    }
    lines.join("\n")
}

fn normalize_cap_spec(spec: &str) -> Option<&'static str> {
    match spec.trim() {
        "ui" | "Ui" | "host:ui" | "host:ui@1" => Some("host:ui@1"),
        "log" | "Log" | "host:log" | "host:log@1" => Some("host:log@1"),
        "storage" | "Storage" | "host:storage" | "host:storage@1" => Some("host:storage@1"),
        "http" | "Http" | "host:http" | "host:http@1" => Some("host:http@1"),
        "canvas" | "Canvas" | "host:canvas" | "host:canvas@1" => Some("host:canvas@1"),
        _ => None,
    }
}

fn allowed_page_caps(tag: &ScriptTag) -> Vec<&'static str> {
    match &tag.caps {
        // The default stays `ui` + `log`: a capability is asked for, never taken, so a page that
        // draws names `canvas` in `caps` (BAD ACTOR 8.Draw D-10).
        None => vec!["host:ui@1", "host:log@1"],
        Some(list) => {
            let mut allowed = Vec::new();
            for item in list {
                if let Some(canon) = normalize_cap_spec(item) {
                    if !allowed.contains(&canon) {
                        allowed.push(canon);
                    }
                }
            }
            allowed
        }
    }
}

fn compute_grants(needs: &[String], allowed: &[&'static str]) -> Result<Grants, String> {
    let mut granted: Vec<String> = Vec::new();
    for need in needs {
        if !allowed.contains(&need.as_str()) {
            return Err(format!(
                "OXS-E0400: page does not grant capability `{need}`"
            ));
        }
        if !granted.contains(need) {
            granted.push(need.clone());
        }
    }
    Ok(Grants::only(granted))
}

fn sanitize_diagnostic_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch == '\n' {
            out.push('\n');
        } else if ch == '\t' {
            out.push(' ');
        } else if ch.is_control() {
            let code = ch as u32;
            if code <= 0xff {
                out.push_str(&format!("\\x{code:02x}"));
            } else {
                out.push_str(&format!("\\u{{{code:x}}}"));
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn format_runtime_error(err: &oxiscript_runtime::Error) -> String {
    match err {
        oxiscript_runtime::Error::Trap(info) => {
            format!("OxiScript trap ({}): {:?} (fuel: {})", info.code(), info.cause, info.fuel_used)
        }
        oxiscript_runtime::Error::Rejected(rej) => {
            format!("{}: {}", rej.code, rej.message)
        }
        other => format!("OxiScript error: {other}"),
    }
}

/// Default compiled `.wasm` module size ceiling for OxiUI page scripts (8 MiB, D-61).
pub const DEFAULT_PAGE_MAX_MODULE_BYTES: usize = 8 << 20;

/// What the embedder gives page scripts beyond `host:ui` (stage U.ChatDemo). The default is
/// nothing: `host:storage` and `host:http` then answer status 19 (unavailable). Only the browser
/// local mode sets it; server-driven and SSH sessions never do.
#[derive(Clone, Debug)]
pub struct PageScriptEnv {
    /// Backend of `host:storage@1` (`None` = unavailable).
    pub storage: Option<Arc<dyn StorageBackend>>,
    /// The operator's `host:http@1` allowlist (`None` = the capability is unavailable).
    pub http_allow: Option<Vec<String>>,
    /// Tests: honour `http://127.0.0.1:<port>` allowlist entries.
    pub http_loopback_test: bool,
    /// Limits override (tests).
    pub http_limits: Option<HttpLimits>,
    /// The operator forbids linked Rust crates for every page (8.N slice 2). Default `false`: a page's explicit
    /// `rust="..."` attribute on its `<script lang="oxs">` is honoured. The environment variable
    /// `OXITERM_FORBID_RUST_CRATES` (any value but empty, `0`, `false`) forbids them too, whatever this says.
    pub forbid_rust: bool,
    /// Optional module size ceiling for page scripts in bytes (D-61). Default `Some(8 << 20)` (8 MiB);
    /// set to `None` to disable the ceiling or `Some(n)` to change it. Overridden by `OXITERM_MAX_SCRIPT_MIB`.
    pub max_module_bytes: Option<usize>,
}

impl Default for PageScriptEnv {
    fn default() -> Self {
        Self {
            storage: None,
            http_allow: None,
            http_loopback_test: false,
            http_limits: None,
            forbid_rust: false,
            max_module_bytes: Some(DEFAULT_PAGE_MAX_MODULE_BYTES),
        }
    }
}

/// Parse `OXITERM_MAX_SCRIPT_MIB`: `"0"`, `"off"`, `"none"`, or `"unlimited"` disables the page
/// script module size ceiling (`Some(None)`); a positive integer sets `Some(Some(n * 1 MiB))`.
pub fn parse_max_module_bytes_env(raw: &str) -> Option<Option<usize>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if s == "0" || s.eq_ignore_ascii_case("off") || s.eq_ignore_ascii_case("none") || s.eq_ignore_ascii_case("unlimited") {
        return Some(None);
    }
    let mib: usize = s.parse().ok()?;
    mib.checked_mul(1024 * 1024).map(Some)
}

/// `OXITERM_MAX_SCRIPT_MIB`: operator override for the OxiUI page-script module size ceiling (D-61).
pub fn operator_max_module_bytes_from_env() -> Option<Option<usize>> {
    let raw = std::env::var("OXITERM_MAX_SCRIPT_MIB").ok()?;
    parse_max_module_bytes_env(&raw)
}

/// `OXITERM_FORBID_RUST_CRATES`: the operator's server-wide switch. It is read from the process environment at
/// every page load, so it takes effect when the server starts with it set (nothing outside the process changes its
/// environment later). Local (browser) mode cannot read it: the server sends it as `forbid_rust` in the page index
/// (BAD ACTOR 8.N slice 2, N2-01).
pub fn operator_forbids_rust_from_env() -> bool {
    std::env::var("OXITERM_FORBID_RUST_CRATES").is_ok_and(|v| !v.is_empty() && v != "0" && v != "false")
}

struct LiveScript {
    page_id: String,
    source_key: String,
    needs: Vec<String>,
    runtime: Runtime,
    ui_inst: Option<Arc<Mutex<UiInstanceState>>>,
    http_inst: Option<Arc<Mutex<HttpInstState>>>,
    next_oxi_tick_ms: Option<i64>,
}

/// Manages `<script lang="oxs">` compilation, lifecycle, hot reload, timers, and diagnostics for
/// an [`EventLoop`](crate::event_loop::EventLoop).
pub struct PageScriptController {
    host: Host,
    store: Arc<PageStateStore>,
    log_sink: Arc<LogSink>,
    ui_provider: Arc<UiProvider>,
    log_provider: Arc<LogProvider>,
    storage_provider: Arc<StorageProvider>,
    http_provider: Arc<HttpProvider>,
    canvas_provider: Arc<CanvasProvider>,
    env: PageScriptEnv,
    /// `host:canvas@1`: the surface of this session's page (sized from its `<canvas>`).
    canvas: CanvasHandle,
    /// The page has a `<canvas>` node: frames are published for the renderer under `canvas_scope`.
    canvas_present: bool,
    canvas_scope: u64,
    next_canvas_frame_ms: i64,
    active_page_id: String,
    active_script_keys: HashSet<String>,
    live: Option<LiveScript>,
    last_error: Option<String>,
    banner_node: Option<NodeId>,
    dev_diagnostics: bool,
    /// The script runs in the visitor's own browser (an environment was plugged in): it is
    /// their code on their machine, so the banner may say what went wrong (no server secrets).
    local_env: bool,
}

impl PageScriptController {
    fn build_host(
        ui_provider: &Arc<UiProvider>,
        log_provider: &Arc<LogProvider>,
        storage_provider: &Arc<StorageProvider>,
        http_provider: &Arc<HttpProvider>,
        canvas_provider: &Arc<CanvasProvider>,
        max_module_bytes: Option<usize>,
    ) -> Host {
        let mut limits = Limits::default();
        // Keep pumps deterministic in both server-driven and browser-local WASM modes.
        limits.pump_wall_micros = 0;
        limits.max_module_bytes = max_module_bytes;

        let host = Host::with_options(
            limits,
            HostOptions {
                entropy: None,
                clock: None,
                no_clock: true,
                max_target: Target::Device,
                // shared host (8.Lim, D-44): a page script may ask for less than the caps, never for
                // more, and never for unlimited fuel (no clock here, and the policy forbids it).
                limits_policy: None,
                notice_sink: None,
                ignore_limit_requests: false,
                module_limit_hint: Some("host: OxiUI page script (set OXITERM_MAX_SCRIPT_MIB=N|off or PageScriptEnv::max_module_bytes to change or disable)".into()),
            },
        );
        host.register(ui_provider.clone())
            .expect("built-in UiProvider interface is valid");
        host.register(log_provider.clone())
            .expect("built-in LogProvider interface is valid");
        host.register(storage_provider.clone())
            .expect("built-in StorageProvider interface is valid");
        host.register(http_provider.clone())
            .expect("built-in HttpProvider interface is valid");
        host.register(canvas_provider.clone())
            .expect("built-in CanvasProvider interface is valid");
        host
    }

    pub fn new(now_ms: i64) -> Self {
        let store = Arc::new(PageStateStore::default());
        let log_sink = LogSink::new(128);
        let ifs = builtin_page_interfaces();
        let ui_itf = ifs[0].clone();
        let ui_provider = UiProvider::new(ui_itf, Arc::clone(&store), now_ms);
        let log_provider = Arc::new(LogProvider::new(
            Arc::clone(&log_sink),
            LogLimits::default(),
        ));
        let storage_provider = StorageProvider::new(ifs[2].clone());
        let http_provider = HttpProvider::new(ifs[3].clone());
        let canvas = CanvasHandle::new(160, 100).expect("default canvas size is valid");
        let canvas_provider = Arc::new(CanvasProvider::new(canvas.clone()));
        let env = PageScriptEnv::default();
        let max_bytes = operator_max_module_bytes_from_env().unwrap_or(env.max_module_bytes);
        let host = Self::build_host(
            &ui_provider,
            &log_provider,
            &storage_provider,
            &http_provider,
            &canvas_provider,
            max_bytes,
        );

        Self {
            host,
            store,
            log_sink,
            ui_provider,
            log_provider,
            storage_provider,
            http_provider,
            canvas_provider,
            env,
            canvas,
            canvas_present: false,
            canvas_scope: 0,
            next_canvas_frame_ms: 0,
            active_page_id: String::new(),
            active_script_keys: HashSet::new(),
            live: None,
            last_error: None,
            banner_node: None,
            dev_diagnostics: false,
            local_env: false,
        }
    }

    pub fn set_dev_diagnostics(&mut self, enabled: bool) {
        self.dev_diagnostics = enabled;
    }

    pub fn dev_diagnostics(&self) -> bool {
        self.dev_diagnostics
    }

    /// Effective module size ceiling in bytes for new page script instantiations (`None` = disabled).
    #[must_use]
    pub fn effective_max_module_bytes(&self) -> Option<usize> {
        operator_max_module_bytes_from_env().unwrap_or(self.env.max_module_bytes)
    }

    /// Plugs in what `host:storage` / `host:http` may use and host module size policy. Call before
    /// the first page loads (the browser local mode does); a live instance keeps the environment it started with.
    pub fn set_env(&mut self, env: PageScriptEnv) {
        self.local_env = env.storage.is_some() || env.http_allow.is_some();
        self.storage_provider.set_backend(env.storage.clone());
        if let Some(l) = env.http_limits {
            self.http_provider.set_limits(l);
        }
        let prev_max = self.effective_max_module_bytes();
        self.env = env;
        let next_max = self.effective_max_module_bytes();
        if next_max != prev_max {
            self.host = Self::build_host(
                &self.ui_provider,
                &self.log_provider,
                &self.storage_provider,
                &self.http_provider,
                &self.canvas_provider,
                next_max,
            );
        }
    }

    /// Work for the embedder's HTTP transport (the browser's `fetch`): new requests and aborts,
    /// including aborts of fetches whose instance is gone (reload, navigation).
    pub fn take_http_outbox(&mut self) -> Vec<HttpOut> {
        let mut out: Vec<HttpOut> = self.http_provider.take_retired().into_iter().map(|id| HttpOut::Cancel { id }).collect();
        if let Some(h) = self.live.as_ref().and_then(|l| l.http_inst.as_ref()) {
            out.extend(h.lock().take_outbox());
        }
        out
    }

    /// Feeds one report of the embedder's transport. `false` when the id is stale or unknown
    /// (another instance, cancelled, finished): it is then ignored.
    pub fn http_deliver(&mut self, id: u64, ev: HttpIn) -> bool {
        self.live.as_ref().and_then(|l| l.http_inst.as_ref()).is_some_and(|h| h.lock().deliver(id, ev))
    }

    /// The effective `host:http` policy for `tag`: the operator list narrowed by the page's
    /// `http-hosts`. `None` when the operator gave none (capability unavailable).
    /// The Rust-crate opt-in of `tag`: exactly the crates its `rust` attribute names, unless the operator forbids
    /// linked crates (then nothing, with the reason in the refusal). Never read from the script source, so a
    /// script cannot grant itself (`honour_main_attribute` stays off); never turned on by a Cargo feature.
    fn rust_policy_for(&self, tag: &ScriptTag) -> RustPolicy {
        if self.env.forbid_rust || operator_forbids_rust_from_env() {
            return RustPolicy { deny_reason: Some("the operator of this server forbids linked Rust crates".to_string()), ..RustPolicy::default() };
        }
        RustPolicy { crates: tag.rust.clone().unwrap_or_default(), honour_main_attribute: false, deny_reason: None }
    }

    fn http_policy_for(&self, tag: &ScriptTag) -> Option<HttpPolicy> {
        let entries = self.env.http_allow.as_ref()?;
        let (op, rejected) = HttpPolicy::from_entries(entries, self.env.http_loopback_test);
        for r in rejected {
            tracing::warn!(entry = %r, "host:http: allowlist entry ignored");
        }
        Some(match &tag.http_hosts {
            Some(page) => op.intersect_page(page),
            // A page that names no hosts reaches none: the allowlist is explicit on both sides.
            None => HttpPolicy::default(),
        })
    }

    /// The owner of the canvas frames the renderer reads (the session scope, see
    /// `render::canvas::CanvasFrames`).
    pub fn set_canvas_scope(&mut self, scope: u64) {
        self.canvas_scope = scope;
    }

    /// Sizes the canvas from the page's `<canvas>` and remembers whether there is one.
    /// Another page (`page_changed`) always gets a fresh black surface and no published frame: the
    /// canvas belongs to the page (BAD ACTOR 8.Draw D-02).
    fn bind_canvas(&mut self, doc: &THTMLDocument, page_changed: bool) {
        let node = doc.arena.iter().map(|(_, n)| n).find(|n| {
            n.tag == oxiterm_proto::dom::NodeTag::Img && n.attrs.src.as_deref() == Some(oxiterm_proto::dom::CANVAS_SRC)
        });
        match node {
            Some(n) => {
                let (w, h) = oxiterm_proto::dom::canvas_px(n.attrs.px_width, n.attrs.px_height);
                // Only a different size replaces the surface: a reload or a render-mode switch of
                // a still picture must not blank it.
                if page_changed || (self.canvas.width(), self.canvas.height()) != (w, h) {
                    self.canvas.set_size(w, h);
                    oxiterm_renderer::render::canvas::CanvasFrames::get().drop_scope(self.canvas_scope);
                }
                self.canvas_present = true;
            }
            None => {
                self.canvas_present = false;
                oxiterm_renderer::render::canvas::CanvasFrames::get().drop_scope(self.canvas_scope);
            }
        }
    }

    /// Publishes the canvas for the renderer when something was drawn; true when it did.
    fn publish_canvas(&mut self) -> bool {
        if !self.canvas.take_dirty() || !self.canvas_present {
            return false;
        }
        let snap = self.canvas.snapshot();
        let (w, h) = (snap.width(), snap.height());
        oxiterm_renderer::render::canvas::CanvasFrames::get().set(
            self.canvas_scope,
            oxiterm_renderer::render::canvas::CanvasFrame { w, h, rgba: snap.into_rgba() },
        )
    }

    fn clear_pending_all(&self) {
        self.ui_provider.clear_pending();
        self.http_provider.clear_pending();
    }

    fn set_error(&mut self, msg: String) {
        let clean = sanitize_diagnostic_text(&msg);
        tracing::warn!(page = %self.active_page_id, error = %clean, "OxiScript diagnostic");
        self.last_error = Some(clean);
    }

    pub fn active_page_id(&self) -> &str {
        &self.active_page_id
    }

    pub fn log_lines(&self) -> Vec<LogLine> {
        self.log_sink.lines()
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn has_live_instance(&self) -> bool {
        self.live.as_ref().is_some_and(|l| !l.runtime.is_poisoned())
    }

    pub fn is_poisoned(&self) -> bool {
        self.live.as_ref().is_some_and(|l| l.runtime.is_poisoned())
    }

    pub fn page_state_store(&self) -> &PageStateStore {
        &self.store
    }

    fn extract_snapshot(state_mgr: &StateManager) -> BTreeMap<String, PageKvVal> {
        let mut snap = BTreeMap::new();
        for (k, v) in state_mgr.iter() {
            if !is_valid_script_key(k) {
                continue;
            }
            if let Some(kv) = PageKvVal::from_state_value(v) {
                if let PageKvVal::Str(s) = &kv {
                    if s.len() > MAX_STR_LEN {
                        continue;
                    }
                }
                snap.insert(k.clone(), kv);
            }
        }
        snap
    }

    fn page_allowed_keys(tag: &ScriptTag) -> Option<BTreeSet<String>> {
        tag.state_keys.as_ref().map(|list| {
            list.iter()
                .filter(|k| is_valid_script_key(k))
                .cloned()
                .collect()
        })
    }

    /// Mirrors any externally modified visible keys from `state_mgr` into `PageStateStore` and
    /// enqueues `OnChange` callbacks for subscribed keys (delivered on the next `tick` / `pump`).
    /// Also disowns any key whose last writer in `state_mgr` is no longer the script.
    pub fn observe_external_state(&mut self, state_mgr: &StateManager) {
        let mut disowned = Vec::new();
        for k in &self.active_script_keys {
            if state_mgr.last_writer(k) != Some(KeyWriter::Script) {
                disowned.push(k.clone());
            }
        }
        for k in disowned {
            self.active_script_keys.remove(&k);
            self.store.disown_script_key(&self.active_page_id, &k);
        }

        let Some(live) = self.live.as_mut() else {
            return;
        };
        if live.runtime.is_poisoned() {
            return;
        }
        let Some(u) = &live.ui_inst else {
            return;
        };
        let snap = Self::extract_snapshot(state_mgr);
        let mut inst = u.lock();
        inst.host_snapshot = snap;
        let visible = inst.visible_keys();
        if visible.is_empty() {
            return;
        }
        let changed = self.store.mirror_visible_from_state_manager(
            &self.active_page_id,
            state_mgr,
            &visible,
        );
        for k in changed {
            inst.queue_change(&k);
        }
    }

    /// Switches logical page scope on navigation: drops non-`_` keys whose last writer was the
    /// outgoing page's script from `state_mgr`, restores incoming page's script-owned keys, and
    /// clears outgoing instance if navigating to a different page.
    pub fn switch_page(
        &mut self,
        new_page_id: &str,
        state_mgr: &mut StateManager,
    ) -> bool {
        let page_changed = self.active_page_id != new_page_id;
        if page_changed {
            let prev_page_id = std::mem::replace(&mut self.active_page_id, new_page_id.to_string());
            for k in self.active_script_keys.drain() {
                if !state_mgr.remove_if_script_owned(&k) {
                    self.store.disown_script_key(&prev_page_id, &k);
                }
            }
            self.live = None;
            self.last_error = None;
            self.banner_node = None;
            self.store.restore_page_to_state_manager(
                new_page_id,
                state_mgr,
                &mut self.active_script_keys,
            );
            return true;
        }
        false
    }

    /// Loads or hot-reloads scripts declared on `doc`.
    ///
    /// On hot reload (`same_page == true` and an instance already exists), swaps the Wasm instance
    /// atomically while keeping host-managed page state. If the new version fails to compile or
    /// initialize, keeps the previous live instance untouched and records `last_error`.
    pub fn load_for_doc(
        &mut self,
        page_id: &str,
        page_ref: Option<&PageRef>,
        page_source: &dyn PageSource,
        doc: &mut THTMLDocument,
        state_mgr: &mut StateManager,
        now_ms: i64,
    ) {
        self.ui_provider.set_now_ms(now_ms);
        let page_changed = self.active_page_id != page_id;
        if page_changed {
            self.switch_page(page_id, state_mgr);
        } else {
            self.observe_external_state(state_mgr);
        }

        self.bind_canvas(doc, page_changed);
        let scripts = doc.scripts().to_vec();
        if scripts.is_empty() {
            self.live = None;
            self.last_error = None;
            self.update_diagnostic_banner(doc);
            return;
        }
        if scripts.len() > 1 {
            self.set_error(format!(
                "OXS-E0433: a page has {} `<script lang=\"oxs\">` tags; at most one is supported",
                scripts.len()
            ));
            self.update_diagnostic_banner(doc);
            return;
        }

        let tag = &scripts[0];
        let src_text = match Self::resolve_script_source(tag, page_ref, page_source) {
            Ok(s) => s,
            Err(e) => {
                self.set_error(e);
                self.update_diagnostic_banner(doc);
                return;
            }
        };

        let rust = self.rust_policy_for(tag);
        if !rust.crates.is_empty() && rust.deny_reason.is_none() {
            // the trust-model notice for this page (what a linked crate keeps and what the building machine risks)
            tracing::warn!(
                page = %page_id,
                crates = %rust.crates.join(","),
                "page script opts in to linked Rust crates: they run inside the Wasm sandbox (fuel-metered, only granted host: capabilities), but a crate's build script and proc-macros run natively with full access to the building machine, and unsafe code in them can corrupt the script's own memory (grammar.md 2.7)"
            );
        }
        let cached = match compile_cached(&src_text, &rust) {
            Ok(c) => c,
            Err(e) => {
                // N2-02 (BAD ACTOR 8.N slice 2): a failed hot reload keeps the previous instance, except when linked
                // crates are now forbidden and that is why the compile failed: the old instance may link them
                if rust.deny_reason.is_some() && e.contains("OXS-E0412") && self.live.as_ref().is_some_and(|l| l.page_id == page_id) {
                    self.live = None;
                }
                self.set_error(e);
                self.update_diagnostic_banner(doc);
                return;
            }
        };

        let allowed = allowed_page_caps(tag);
        let grants = match compute_grants(&cached.needs, &allowed) {
            Ok(g) => g,
            Err(e) => {
                self.set_error(e);
                self.update_diagnostic_banner(doc);
                return;
            }
        };

        let allowed_keys = Self::page_allowed_keys(tag);
        if let Some(ref granted) = allowed_keys {
            self.store
                .mirror_visible_from_state_manager(page_id, state_mgr, granted);
        }
        self.ui_provider
            .prepare_next(allowed_keys, Self::extract_snapshot(state_mgr));
        self.http_provider.prepare_next(self.http_policy_for(tag));
        self.http_provider.set_now_ms(now_ms);

        let same_page_reload = self
            .live
            .as_ref()
            .is_some_and(|l| l.page_id == page_id);

        if same_page_reload {
            let same_needs = self
                .live
                .as_ref()
                .is_some_and(|l| l.needs == cached.needs);
            let page_snap = self.store.snapshot_page(page_id);
            self.clear_pending_all();
            if same_needs {
                let res = self
                    .live
                    .as_mut()
                    .expect("checked")
                    .runtime
                    .reload(&cached.wasm);
                match res {
                    Ok(_) => {
                        let ui_inst = self.ui_provider.take_pending();
                        let http_inst = self.http_provider.take_pending();
                        if let Some(live) = self.live.as_mut() {
                            live.source_key = src_text;
                            live.ui_inst = ui_inst;
                            live.http_inst = http_inst;
                            live.next_oxi_tick_ms = None;
                        }
                        self.last_error = None;
                        self.post_guest_step(state_mgr, now_ms);
                    }
                    Err(e) => {
                        self.store.restore_page_snapshot(page_id, page_snap);
                        self.clear_pending_all();
                        self.set_error(format_runtime_error(&e));
                    }
                }
            } else {
                match self.host.instantiate_in(&cached.wasm, grants, page_id) {
                    Ok(new_rt) => {
                        let ui_inst = self.ui_provider.take_pending();
                        let http_inst = self.http_provider.take_pending();
                        self.live = Some(LiveScript {
                            page_id: page_id.to_string(),
                            source_key: src_text,
                            needs: cached.needs,
                            runtime: new_rt,
                            ui_inst,
                            http_inst,
                            next_oxi_tick_ms: None,
                        });
                        self.last_error = None;
                        self.post_guest_step(state_mgr, now_ms);
                    }
                    Err(e) => {
                        self.store.restore_page_snapshot(page_id, page_snap);
                        self.clear_pending_all();
                        self.set_error(format_runtime_error(&e));
                    }
                }
            }
            self.update_diagnostic_banner(doc);
            return;
        }

        self.clear_pending_all();
        match self.host.instantiate_in(&cached.wasm, grants, page_id) {
            Ok(rt) => {
                let ui_inst = self.ui_provider.take_pending();
                        let http_inst = self.http_provider.take_pending();
                self.live = Some(LiveScript {
                    page_id: page_id.to_string(),
                    source_key: src_text,
                    needs: cached.needs,
                    runtime: rt,
                    ui_inst,
                    http_inst,
                    next_oxi_tick_ms: None,
                });
                self.last_error = None;
                self.post_guest_step(state_mgr, now_ms);
            }
            Err(e) => {
                self.clear_pending_all();
                self.set_error(format_runtime_error(&e));
            }
        }
        self.update_diagnostic_banner(doc);
    }

    fn resolve_script_source(
        tag: &ScriptTag,
        page_ref: Option<&PageRef>,
        page_source: &dyn PageSource,
    ) -> Result<String, String> {
        if let Some(inline) = &tag.inline {
            return Ok(inline.clone());
        }
        let rel = tag
            .src
            .as_deref()
            .ok_or_else(|| "script tag missing inline body and src".to_string())?;
        let pr = page_ref.ok_or_else(|| format!("cannot resolve script `{rel}` without page ref"))?;
        page_source
            .load_text_asset(pr, rel)
            .map_err(|e| format!("failed to load script `{rel}`: {e}"))
    }

    /// Pumps queued callbacks + releases up to the per-turn fuel and callback budgets.
    fn pump_live_bounded(live: &mut LiveScript, canvas: &CanvasHandle, include_tick_events: bool) -> Result<(), String> {
        if live.runtime.is_poisoned() {
            return Ok(());
        }
        if let Some(u) = &live.ui_inst {
            u.lock().allow_tick_events = include_tick_events;
        }
        if let Some(h) = &live.http_inst {
            h.lock().set_allow_events(include_tick_events);
        }
        let mut total_fuel = 0u64;
        let mut callbacks_run = 0usize;
        let mut result = Ok(());
        for _ in 0..(MAX_CALLBACKS_PER_TURN * 4) {
            let ui_work = live.ui_inst.as_ref().is_some_and(|u| {
                let g = u.lock();
                if include_tick_events {
                    g.has_pending_work()
                } else {
                    g.has_pending_action_or_release()
                }
            });
            let http_work = live.http_inst.as_ref().is_some_and(|h| {
                let g = h.lock();
                if include_tick_events {
                    g.has_pending_work()
                } else {
                    g.has_pending_releases()
                }
            });
            let has_work = ui_work || http_work || canvas.has_due();
            if !has_work {
                break;
            }
            match live.runtime.pump() {
                Ok(stats) => {
                    if let Some(u) = &live.ui_inst {
                        u.lock().current_timer_nesting = 0;
                    }
                    if stats.delivered > 0 {
                        callbacks_run += stats.delivered;
                        total_fuel = total_fuel.saturating_add(live.runtime.last_fuel_used());
                    }
                    if total_fuel >= MAX_PUMP_FUEL_PER_TURN || callbacks_run >= MAX_CALLBACKS_PER_TURN {
                        // Drain any releases queued by the last callback (`take_events` returns []
                        // while releases are pending).
                        for _ in 0..8 {
                            let more_rel = live
                                .ui_inst
                                .as_ref()
                                .is_some_and(|u| u.lock().has_pending_releases())
                                || live.http_inst.as_ref().is_some_and(|h| h.lock().has_pending_releases());
                            if !more_rel {
                                break;
                            }
                            if let Err(e) = live.runtime.pump() {
                                result = Err(format_runtime_error(&e));
                                break;
                            }
                        }
                        break;
                    }
                }
                Err(e) => {
                    if let Some(u) = &live.ui_inst {
                        u.lock().current_timer_nesting = 0;
                    }
                    result = Err(format_runtime_error(&e));
                    break;
                }
            }
        }
        if let Some(u) = &live.ui_inst {
            u.lock().allow_tick_events = false;
        }
        if let Some(h) = &live.http_inst {
            h.lock().set_allow_events(false);
        }
        result
    }

    /// Runs `rt.pump()` (delivering queued actions + `oxi_release` + between-event GC),
    /// advances initial `oxi_tick(now_ms)`, and mirrors script dirty keys to `state_mgr`.
    fn post_guest_step(&mut self, state_mgr: &mut StateManager, now_ms: i64) -> bool {
        let mut error_msg: Option<String> = None;
        let mut render_wanted = false;

        let canvas = self.canvas.clone();
        if let Some(live) = self.live.as_mut() {
            if let Err(err) = Self::pump_live_bounded(live, &canvas, false) {
                error_msg = Some(err);
            }
            if error_msg.is_none() && !live.runtime.is_poisoned() {
                match live.runtime.tick(now_ms) {
                    Ok(next) => {
                        live.next_oxi_tick_ms = (next >= 0)
                            .then(|| next.max(now_ms.saturating_add(MIN_NESTED_TIMEOUT_MS)));
                    }
                    Err(e) => error_msg = Some(format_runtime_error(&e)),
                }
            }
            if let Some(u) = &live.ui_inst {
                let mut g = u.lock();
                render_wanted |= g.take_render_requested();
                if error_msg.is_none() {
                    error_msg = g.action_queue_error.take();
                }
            }
        }

        if let Some(err) = error_msg {
            self.set_error(err);
            render_wanted = true;
        }

        let state_changed = self.store.sync_dirty_to_state_manager(
            &self.active_page_id,
            state_mgr,
            &mut self.active_script_keys,
        );
        let canvas_changed = self.publish_canvas();
        render_wanted || state_changed || canvas_changed
    }

    /// Dispatches a THTML `event-htmx` target to the active page script if a matching `on_action`
    /// callback or `@host export` handler exists.
    ///
    /// Returns `Some(needs_render)` if the script handled the action (or trapped while handling it),
    /// or `None` if no script handler exists for `target`.
    pub fn try_handle_action(
        &mut self,
        target: &str,
        doc: &mut THTMLDocument,
        state_mgr: &mut StateManager,
        now_ms: i64,
    ) -> Option<bool> {
        let has_live = self.live.as_ref().is_some_and(|l| !l.runtime.is_poisoned());
        if !has_live {
            // Read from the page itself at call time (no cached flag that a document swap could
            // leave stale): a page without a script keeps the App Server path.
            if doc.scripts().is_empty() {
                return None;
            }
            // Fail closed: the script owns this page's actions and it is dead (D-40). Swallow the
            // action instead of letting it fall through to the App Server path with the bound
            // state (a private message, a key hint). The banner tells the visitor to reload.
            if self.last_error.is_none() {
                self.set_error("OxiScript: the page script stopped; its actions are off. Reload the page.".to_string());
                self.update_diagnostic_banner(doc);
                return Some(true);
            }
            return Some(false);
        }

        self.ui_provider.set_now_ms(now_ms);
        self.http_provider.set_now_ms(now_ms);
        self.observe_external_state(state_mgr);

        let canvas = self.canvas.clone();
        let live = self.live.as_mut()?;
        if let Some(h) = &live.http_inst {
            h.lock().set_now_ms(now_ms);
        }

        let clean = target.strip_prefix("oxs:").unwrap_or(target);
        let (fn_name, arg_str) = match clean.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (clean, None),
        };

        let has_cb = live
            .ui_inst
            .as_ref()
            .is_some_and(|u| u.lock().actions.contains_key(clean));
        let export_sig = live.runtime.export_type(fn_name).map(|(p, r)| (p.to_vec(), r.to_vec()));

        if !has_cb && export_sig.is_none() {
            return None;
        }

        let mut error_msg: Option<String> = None;

        if has_cb {
            if let Some(u) = &live.ui_inst {
                u.lock().queue_action(clean);
            }
            if let Err(err) = Self::pump_live_bounded(live, &canvas, false) {
                error_msg = Some(err);
            }
        }

        if error_msg.is_none() && !live.runtime.is_poisoned() {
            if let Some((params, _results)) = export_sig {
                let args: Vec<Value> = if params.is_empty() && arg_str.is_none() {
                    Vec::new()
                } else if params.len() == 2 && params.iter().all(|p| format!("{p:?}") == "I32") {
                    vec![Value::Str(arg_str.unwrap_or(clean).to_string())]
                } else {
                    Vec::new()
                };
                if !params.is_empty() && args.is_empty() {
                    error_msg = Some(format!(
                        "OxiScript action `{fn_name}` expects incompatible @host parameters"
                    ));
                } else if let Err(e) = live.runtime.call_export(fn_name, &args) {
                    error_msg = Some(format_runtime_error(&e));
                }
            }
        }

        let render_wanted = if let Some(err) = error_msg {
            self.set_error(err);
            self.update_diagnostic_banner(doc);
            true
        } else {
            let rendered = self.post_guest_step(state_mgr, now_ms);
            if self.last_error.is_some() {
                self.update_diagnostic_banner(doc);
            }
            rendered
        };
        Some(render_wanted)
    }

    /// Drives queued `OnChange` callbacks, due `host:ui` timers, and `oxi_tick(now_ms)` on
    /// [`EventLoop::tick`]. Returns `true` when the page should re-render.
    pub fn tick(
        &mut self,
        doc: &mut THTMLDocument,
        state_mgr: &mut StateManager,
        now_ms: i64,
    ) -> bool {
        let has_live = self.live.as_ref().is_some_and(|l| !l.runtime.is_poisoned());
        if !has_live {
            return false;
        }

        self.ui_provider.set_now_ms(now_ms);
        self.http_provider.set_now_ms(now_ms);
        self.observe_external_state(state_mgr);

        let canvas = self.canvas.clone();
        if self.canvas_present && canvas.wants_frames() && now_ms >= self.next_canvas_frame_ms {
            // About 30 frames per second; the callback gets the frame counter, not the time.
            canvas.request_frame();
            self.next_canvas_frame_ms = now_ms.saturating_add(CANVAS_FRAME_MS);
        }
        let live = self.live.as_mut().expect("checked");
        if let Some(h) = &live.http_inst {
            h.lock().expire(now_ms);
        }

        let fired = live
            .ui_inst
            .as_ref()
            .map(|u| u.lock().advance_timers(now_ms))
            .unwrap_or(0);

        let tick_due = live
            .next_oxi_tick_ms
            .is_some_and(|due| due <= now_ms);

        let has_pending = live
            .ui_inst
            .as_ref()
            .is_some_and(|u| u.lock().has_pending_work())
            || live.http_inst.as_ref().is_some_and(|h| h.lock().has_pending_work())
            || canvas.has_due();

        if fired == 0 && !tick_due && !has_pending {
            return false;
        }

        let mut error_msg = Self::pump_live_bounded(live, &canvas, true).err();

        if error_msg.is_none() && !live.runtime.is_poisoned() {
            match live.runtime.tick(now_ms) {
                Ok(next) => {
                    live.next_oxi_tick_ms = (next >= 0)
                        .then(|| next.max(now_ms.saturating_add(MIN_NESTED_TIMEOUT_MS)));
                }
                Err(e) => error_msg = Some(format_runtime_error(&e)),
            }
        }

        let mut render_wanted = false;
        if let Some(u) = &live.ui_inst {
            let mut g = u.lock();
            render_wanted |= g.take_render_requested();
            if error_msg.is_none() {
                error_msg = g.action_queue_error.take();
            }
        }
        if let Some(err) = error_msg {
            self.set_error(err);
            self.update_diagnostic_banner(doc);
            render_wanted = true;
        }
        let state_changed = self.store.sync_dirty_to_state_manager(
            &self.active_page_id,
            state_mgr,
            &mut self.active_script_keys,
        );
        let canvas_changed = self.publish_canvas();
        render_wanted || state_changed || canvas_changed
    }

    /// Returns the earliest deadline (in host ms) of any pending event, armed timer, or `oxi_tick`,
    /// or `None` when idle.
    pub fn next_deadline_ms(&self) -> Option<i64> {
        let live = self.live.as_ref()?;
        if live.runtime.is_poisoned() {
            return None;
        }
        let timer_due = live.ui_inst.as_ref().and_then(|u| {
            let g = u.lock();
            if g.has_pending_work() {
                Some(g.now_ms)
            } else {
                g.next_deadline_ms()
            }
        });
        let http_due = live.http_inst.as_ref().and_then(|h| h.lock().next_deadline_ms());
        let canvas_due = (self.canvas_present && self.canvas.wants_frames()).then_some(self.next_canvas_frame_ms);
        let http_due = match (http_due, canvas_due) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let timer_due = match (timer_due, http_due) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        match (timer_due, live.next_oxi_tick_ms) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    /// Inserts or removes the diagnostic banner node in `doc` matching `self.last_error`.
    pub fn update_diagnostic_banner(&mut self, doc: &mut THTMLDocument) {
        if let Some(old_id) = self.banner_node.take() {
            if let Some(root) = doc.arena.get_mut(doc.root) {
                root.children.retain(|&c| c != old_id);
            }
            doc.arena.remove(old_id);
            doc.mark_dirty(doc.root);
        }

        let Some(msg) = &self.last_error else {
            return;
        };

        let mut banner = Node::new(NodeTag::Box);
        banner.style.flex_direction = FlexDirection::Column;
        banner.style.bg = AnsiColor::TrueColor(110, 20, 25);
        banner.style.fg = AnsiColor::TrueColor(255, 240, 240);
        banner.style.border = Some(BorderStyle {
            fg: AnsiColor::TrueColor(248, 113, 113),
            chars: BorderChars::single(),
        });
        banner.style.padding = Rect {
            top: 1.0,
            right: 1.0,
            bottom: 1.0,
            left: 1.0,
        };
        banner.attrs.id = Some("oxs-diagnostic-banner".to_string());
        // Out of the flow, over the top-left corner of the page and no wider than the page: the
        // banner must never push the page aside or clip it (the screen root lays out in a row).
        banner.style.position = oxiterm_proto::style::Position::Absolute;
        banner.style.top = Some(0.0);
        banner.style.left = Some(0.0);
        banner.style.z_index = Some(1000);
        let page_w = doc
            .arena
            .get(doc.root)
            .and_then(|r| r.children.iter().find_map(|&c| doc.arena.get(c).and_then(|n| n.style.width)))
            .unwrap_or(60.0);
        banner.style.width = Some(page_w.clamp(24.0, 100.0));

        let mut title = Node::new(NodeTag::Text);
        title.text = Some("[OxiScript Error]".to_string());
        title.style.font.weight = Some(FontWeight::Absolute(700));
        title.style.fg = AnsiColor::TrueColor(255, 210, 120);

        let mut body = Node::new(NodeTag::Text);
        let display_msg = if self.dev_diagnostics || self.local_env {
            sanitize_diagnostic_text(msg)
        } else {
            "Script error".to_string()
        };
        body.text = Some(display_msg);
        body.style.wrap = WrapMode::Word;
        body.style.fg = AnsiColor::TrueColor(255, 240, 240);

        let banner_id = doc.arena.alloc(banner);
        let title_id = doc.arena.alloc(title);
        let body_id = doc.arena.alloc(body);
        if let Some(b) = doc.arena.get_mut(banner_id) {
            b.children.push(title_id);
            b.children.push(body_id);
        }
        if let Some(root) = doc.arena.get_mut(doc.root) {
            root.children.insert(0, banner_id);
        }
        doc.mark_dirty(banner_id);
        doc.mark_dirty(doc.root);
        self.banner_node = Some(banner_id);
    }
}
