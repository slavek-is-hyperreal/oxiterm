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
use oxiscript_check::NoLoader;
use oxiscript_lower::{compile_program, CompileOutput, Diagnostics, Options};
use oxiscript_runtime::{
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
use crate::state::{StateManager, StateValue};

pub const STATUS_NOT_SET: i32 = 16;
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
                    mgr.set(k.clone(), sv);
                    changed = true;
                }
                active_keys.insert(k);
            }
        }
        changed
    }

    /// Restores script-owned keys for `page_id` into `mgr` on page navigation.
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
        for k in &page.script_written {
            if let Some(v) = page.values.get(k) {
                let sv = v.to_state_value();
                if mgr.get(k) != Some(&sv) {
                    mgr.set(k.clone(), sv);
                    changed = true;
                }
                active_keys.insert(k.clone());
            }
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
    closure: u32,
    seq: u64,
}

struct QueuedUiEvent {
    ev: CallbackEvent,
    release_after_take: Option<u32>,
}

/// Live `host:ui@1` instance state, dropped atomically on reload or instance teardown.
pub struct UiInstanceState {
    now_ms: i64,
    next_seq: u64,
    actions: BTreeMap<String, u32>,
    change_watchers: BTreeMap<String, u32>,
    declared_keys: BTreeSet<String>,
    page_allowed_keys: Option<BTreeSet<String>>,
    host_snapshot: BTreeMap<String, PageKvVal>,
    timers: HandleTable<TimerEntry>,
    pending_events: VecDeque<QueuedUiEvent>,
    releases: VecDeque<u32>,
    render_requested: bool,
    dropped_callbacks: u64,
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
            actions: BTreeMap::new(),
            change_watchers: BTreeMap::new(),
            declared_keys: BTreeSet::new(),
            page_allowed_keys,
            host_snapshot,
            timers: HandleTable::new(MAX_TIMERS, seed),
            pending_events: VecDeque::new(),
            releases: VecDeque::new(),
            render_requested: false,
            dropped_callbacks: 0,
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

    fn queue_action(&mut self, action: &str) -> bool {
        let Some(&closure) = self.actions.get(action) else {
            return false;
        };
        if self.pending_events.len() >= MAX_TIMERS * 4 {
            self.dropped_callbacks += 1;
            return true;
        }
        self.pending_events.push_back(QueuedUiEvent {
            ev: CallbackEvent {
                callback: "OnAction".to_string(),
                closure,
                args: vec![Value::Str(action.to_string())],
            },
            release_after_take: None,
        });
        true
    }

    fn queue_change(&mut self, key: &str) -> bool {
        let Some(&closure) = self.change_watchers.get(key) else {
            return false;
        };
        let already_pending = self.pending_events.iter().any(|q| {
            q.ev.callback == "OnChange"
                && q.ev.args.first().is_some_and(|v| matches!(v, Value::Str(k) if k == key))
        });
        if already_pending {
            return true;
        }
        if self.pending_events.len() >= MAX_TIMERS * 4 {
            self.dropped_callbacks += 1;
            return true;
        }
        self.pending_events.push_back(QueuedUiEvent {
            ev: CallbackEvent {
                callback: "OnChange".to_string(),
                closure,
                args: vec![Value::Str(key.to_string())],
            },
            release_after_take: None,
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
                let mut next = entry.due_ms.saturating_add(period);
                if next <= now_ms {
                    next = now_ms.saturating_add(period);
                }
                if let Some(e) = self.timers.get_mut(h) {
                    e.due_ms = next;
                }
                self.pending_events.push_back(QueuedUiEvent {
                    ev: CallbackEvent {
                        callback: "OnTimer".to_string(),
                        closure: entry.closure,
                        args: vec![Value::I32(h as i32), Value::I64(now_ms)],
                    },
                    release_after_take: None,
                });
            } else {
                self.timers.remove(h);
                self.pending_events.push_back(QueuedUiEvent {
                    ev: CallbackEvent {
                        callback: "OnTimer".to_string(),
                        closure: entry.closure,
                        args: vec![Value::I32(h as i32), Value::I64(now_ms)],
                    },
                    // Keep closure retained during `deliver`; enqueue `oxi_release` only after `take_events`.
                    release_after_take: Some(entry.closure),
                });
            }
            fired += 1;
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

    fn has_pending_work(&self) -> bool {
        !self.pending_events.is_empty() || !self.releases.is_empty()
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
                if !is_valid_script_key(&key) {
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
                if !is_valid_script_key(&key) {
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
                if let Some(old) = inst.actions.get(&action).copied() {
                    Self::push_release(&mut inst, old)?;
                    inst.actions.insert(action, closure);
                    return Ok(None);
                }
                if inst.actions.len() >= MAX_ACTIONS {
                    Self::push_release(&mut inst, closure)?;
                    return Err(HostError::Status(STATUS_LIMIT));
                }
                inst.actions.insert(action, closure);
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
                if let Some(old) = inst.change_watchers.get(&key).copied() {
                    Self::push_release(&mut inst, old)?;
                    inst.change_watchers.insert(key.clone(), closure);
                } else if inst.change_watchers.len() >= MAX_CHANGE_WATCHERS {
                    Self::push_release(&mut inst, closure)?;
                    return Err(HostError::Status(STATUS_LIMIT));
                } else {
                    if !inst.declared_keys.contains(&key)
                        && inst.declared_keys.len() >= MAX_KEYS_PER_PAGE
                    {
                        Self::push_release(&mut inst, closure)?;
                        return Err(HostError::Status(STATUS_LIMIT));
                    }
                    inst.change_watchers.insert(key.clone(), closure);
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
                inst.next_seq = inst.next_seq.wrapping_add(1);
                let seq = inst.next_seq;
                let due_ms = inst.now_ms.saturating_add(i64::from(ms_raw));
                let entry = TimerEntry {
                    due_ms,
                    interval_ms: repeating.then_some(i64::from(ms_raw)),
                    closure,
                    seq,
                };
                match inst.timers.insert(entry) {
                    Some(handle) => Ok(Some(Value::I32(handle as i32))),
                    None => {
                        Self::push_release(&mut inst, closure)?;
                        Err(HostError::Status(STATUS_LIMIT))
                    }
                }
            }
            "cancel_timer" => {
                let handle = Self::i32_arg(args, 0)? as u32;
                let mut inst = self.inst.lock();
                match inst.timers.remove(handle) {
                    Some(entry) => {
                        Self::push_release(&mut inst, entry.closure)?;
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
        let mut out = Vec::new();
        while out.len() < max {
            let Some(q) = inst.pending_events.pop_front() else {
                break;
            };
            if let Some(rel) = q.release_after_take {
                if inst.releases.len() < MAX_PENDING_RELEASES {
                    inst.releases.push_back(rel);
                }
            }
            out.push(q.ev);
        }
        out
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

fn builtin_page_interfaces() -> Vec<Interface> {
    let mut v = idl::parse(idl::UI_IDL).expect("built-in UI IDL is valid");
    v.extend(idl::parse(idl::EXAMPLE_LOG_IDL).expect("built-in Log IDL is valid"));
    v
}

fn compile_cached(src: &str) -> Result<CachedModule, String> {
    let hash = fnv1a_64(src.as_bytes());
    {
        let cache = compile_cache().lock();
        if let Some(bucket) = cache.get(&hash) {
            if let Some((_, m)) = bucket.iter().find(|(s, _)| s == src) {
                return Ok(m.clone());
            }
        }
    }

    let interfaces = builtin_page_interfaces();
    let opts = Options {
        target: Target::Device,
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
        .push((src.to_string(), module.clone()));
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
        _ => None,
    }
}

fn allowed_page_caps(tag: &ScriptTag) -> Vec<&'static str> {
    match &tag.caps {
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

struct LiveScript {
    page_id: String,
    source_key: String,
    needs: Vec<String>,
    runtime: Runtime,
    ui_inst: Option<Arc<Mutex<UiInstanceState>>>,
    next_oxi_tick_ms: Option<i64>,
}

/// Manages `<script lang="oxs">` compilation, lifecycle, hot reload, timers, and diagnostics for
/// an [`EventLoop`](crate::event_loop::EventLoop).
pub struct PageScriptController {
    host: Host,
    store: Arc<PageStateStore>,
    log_sink: Arc<LogSink>,
    ui_provider: Arc<UiProvider>,
    active_page_id: String,
    active_script_keys: HashSet<String>,
    live: Option<LiveScript>,
    last_error: Option<String>,
    banner_node: Option<NodeId>,
}

impl PageScriptController {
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

        let mut limits = Limits::default();
        // Keep pumps deterministic in both server-driven and browser-local WASM modes.
        limits.pump_wall_micros = 0;

        let host = Host::with_options(
            limits,
            HostOptions {
                entropy: None,
                clock: None,
                no_clock: true,
                max_target: Target::Device,
            },
        );
        host.register(ui_provider.clone())
            .expect("built-in UiProvider interface is valid");
        host.register(log_provider)
            .expect("built-in LogProvider interface is valid");

        Self {
            host,
            store,
            log_sink,
            ui_provider,
            active_page_id: String::new(),
            active_script_keys: HashSet::new(),
            live: None,
            last_error: None,
            banner_node: None,
        }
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
    pub fn observe_external_state(&mut self, state_mgr: &StateManager) {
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

    /// Switches logical page scope on navigation: drops non-`_` keys written by the outgoing
    /// page's script from `state_mgr`, restores incoming page's saved script keys, and clears
    /// outgoing instance if navigating to a different page.
    pub fn switch_page(
        &mut self,
        new_page_id: &str,
        state_mgr: &mut StateManager,
    ) -> bool {
        let page_changed = self.active_page_id != new_page_id;
        if page_changed {
            for k in self.active_script_keys.drain() {
                state_mgr.remove(&k);
            }
            self.active_page_id = new_page_id.to_string();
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
        if self.active_page_id != page_id {
            self.switch_page(page_id, state_mgr);
        } else {
            self.observe_external_state(state_mgr);
        }

        let scripts = doc.scripts().to_vec();
        if scripts.is_empty() {
            self.live = None;
            self.last_error = None;
            self.update_diagnostic_banner(doc);
            return;
        }
        if scripts.len() > 1 {
            self.last_error = Some(
                "OXS-E0000: at most one <script lang=\"oxs\"> tag per page is supported in 8.S1"
                    .to_string(),
            );
            self.update_diagnostic_banner(doc);
            return;
        }

        let tag = &scripts[0];
        let src_text = match Self::resolve_script_source(tag, page_ref, page_source) {
            Ok(s) => s,
            Err(e) => {
                self.last_error = Some(e);
                self.update_diagnostic_banner(doc);
                return;
            }
        };

        let cached = match compile_cached(&src_text) {
            Ok(c) => c,
            Err(e) => {
                self.last_error = Some(e);
                self.update_diagnostic_banner(doc);
                return;
            }
        };

        let allowed = allowed_page_caps(tag);
        let grants = match compute_grants(&cached.needs, &allowed) {
            Ok(g) => g,
            Err(e) => {
                self.last_error = Some(e);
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
            self.ui_provider.clear_pending();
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
                        if let Some(live) = self.live.as_mut() {
                            live.source_key = src_text;
                            live.ui_inst = ui_inst;
                            live.next_oxi_tick_ms = None;
                        }
                        self.last_error = None;
                        self.post_guest_step(state_mgr, now_ms);
                    }
                    Err(e) => {
                        self.store.restore_page_snapshot(page_id, page_snap);
                        self.ui_provider.clear_pending();
                        self.last_error = Some(format_runtime_error(&e));
                    }
                }
            } else {
                match self.host.instantiate_in(&cached.wasm, grants, page_id) {
                    Ok(new_rt) => {
                        let ui_inst = self.ui_provider.take_pending();
                        self.live = Some(LiveScript {
                            page_id: page_id.to_string(),
                            source_key: src_text,
                            needs: cached.needs,
                            runtime: new_rt,
                            ui_inst,
                            next_oxi_tick_ms: None,
                        });
                        self.last_error = None;
                        self.post_guest_step(state_mgr, now_ms);
                    }
                    Err(e) => {
                        self.store.restore_page_snapshot(page_id, page_snap);
                        self.ui_provider.clear_pending();
                        self.last_error = Some(format_runtime_error(&e));
                    }
                }
            }
            self.update_diagnostic_banner(doc);
            return;
        }

        self.ui_provider.clear_pending();
        match self.host.instantiate_in(&cached.wasm, grants, page_id) {
            Ok(rt) => {
                let ui_inst = self.ui_provider.take_pending();
                self.live = Some(LiveScript {
                    page_id: page_id.to_string(),
                    source_key: src_text,
                    needs: cached.needs,
                    runtime: rt,
                    ui_inst,
                    next_oxi_tick_ms: None,
                });
                self.last_error = None;
                self.post_guest_step(state_mgr, now_ms);
            }
            Err(e) => {
                self.ui_provider.clear_pending();
                self.last_error = Some(format_runtime_error(&e));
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

    /// Runs `rt.pump()` (delivering queued callbacks + `oxi_release` + between-event GC),
    /// advances initial `oxi_tick(now_ms)`, and mirrors script dirty keys to `state_mgr`.
    fn post_guest_step(&mut self, state_mgr: &mut StateManager, now_ms: i64) -> bool {
        let mut error_msg: Option<String> = None;
        let mut render_wanted = false;

        if let Some(live) = self.live.as_mut() {
            if !live.runtime.is_poisoned() {
                if let Err(e) = live.runtime.pump() {
                    error_msg = Some(format_runtime_error(&e));
                } else {
                    let more_releases = live
                        .ui_inst
                        .as_ref()
                        .is_some_and(|u| u.lock().has_pending_releases());
                    if more_releases {
                        if let Err(e) = live.runtime.pump() {
                            error_msg = Some(format_runtime_error(&e));
                        }
                    }
                }
            }
            if error_msg.is_none() && !live.runtime.is_poisoned() {
                match live.runtime.tick(now_ms) {
                    Ok(next) => live.next_oxi_tick_ms = (next >= 0).then_some(next),
                    Err(e) => error_msg = Some(format_runtime_error(&e)),
                }
            }
            if let Some(u) = &live.ui_inst {
                render_wanted |= u.lock().take_render_requested();
            }
        }

        if let Some(err) = error_msg {
            self.last_error = Some(err);
            render_wanted = true;
        }

        let state_changed = self.store.sync_dirty_to_state_manager(
            &self.active_page_id,
            state_mgr,
            &mut self.active_script_keys,
        );
        render_wanted || state_changed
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
            return None;
        }

        self.ui_provider.set_now_ms(now_ms);
        self.observe_external_state(state_mgr);

        let live = self.live.as_mut()?;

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
            if let Err(e) = live.runtime.pump() {
                error_msg = Some(format_runtime_error(&e));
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
            self.last_error = Some(err);
            self.update_diagnostic_banner(doc);
            true
        } else {
            self.post_guest_step(state_mgr, now_ms)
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
        self.observe_external_state(state_mgr);

        let live = self.live.as_mut().expect("checked");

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
            .is_some_and(|u| u.lock().has_pending_work());

        if fired == 0 && !tick_due && !has_pending {
            return false;
        }

        let mut error_msg: Option<String> = None;
        if let Err(e) = live.runtime.pump() {
            error_msg = Some(format_runtime_error(&e));
        } else if live
            .ui_inst
            .as_ref()
            .is_some_and(|u| u.lock().has_pending_releases())
        {
            if let Err(e) = live.runtime.pump() {
                error_msg = Some(format_runtime_error(&e));
            }
        }

        if error_msg.is_none() && !live.runtime.is_poisoned() {
            match live.runtime.tick(now_ms) {
                Ok(next) => live.next_oxi_tick_ms = (next >= 0).then_some(next),
                Err(e) => error_msg = Some(format_runtime_error(&e)),
            }
        }

        let mut render_wanted = false;
        if let Some(u) = &live.ui_inst {
            render_wanted |= u.lock().take_render_requested();
        }
        if let Some(err) = error_msg {
            self.last_error = Some(err);
            self.update_diagnostic_banner(doc);
            render_wanted = true;
        }
        let state_changed = self.store.sync_dirty_to_state_manager(
            &self.active_page_id,
            state_mgr,
            &mut self.active_script_keys,
        );
        render_wanted || state_changed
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

        let mut title = Node::new(NodeTag::Text);
        title.text = Some("[OxiScript Error]".to_string());
        title.style.font.weight = Some(FontWeight::Absolute(700));
        title.style.fg = AnsiColor::TrueColor(255, 210, 120);

        let mut body = Node::new(NodeTag::Text);
        body.text = Some(msg.clone());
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
