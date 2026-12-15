//! The capability model.
//!
//! A *capability* is a host object implementing one IDL [`Interface`]. The
//! embedder registers a [`CapabilityProvider`] per interface on the
//! [`crate::Host`]; each [`crate::Runtime`] instance gets its own
//! [`Capability`] object per `needs` line of its manifest (created by the
//! provider, so per-instance tables such as slot handles are naturally
//! isolated, while state *shared across reloads* lives behind the provider).
//!
//! What an implementation can and cannot do:
//! * it receives **host-owned copies** of the arguments ([`Value`]): strings
//!   are already validated UTF-8, narrow integers are range-checked, copy
//!   sizes are capped by [`crate::Limits::max_host_payload`];
//! * it never sees guest memory, the engine, the store or the instance, so it
//!   cannot call back into the guest (the no-re-entrancy rule is structural);
//! * results come back as [`Value`]s; the runtime does all pointer work
//!   (scratch/out-buffer protocol, `(status, T)` flattening, bounds checks);
//! * it is never called with an invalid or revoked *capability* handle (the
//!   runtime validates that first). Handles *it* hands out (IDL `handle`
//!   types such as `Slot`) are its own business: use [`crate::HandleTable`]
//!   and answer `Err(HostError::Denied)` for a bad one.

use oxiscript_abi::idl::{IdlFn, Interface};

/// A value crossing the host boundary (also used for exported-function
/// arguments/results). `Handle` and callback parameters travel as `I32`.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
    Str(String),
    Bytes(Vec<u8>),
}

/// How a capability call fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostError {
    /// Bad/revoked capability or handle: status `2` for functions that have a
    /// status result, otherwise the instance traps (abi.md 5.1).
    Denied,
    /// A host-defined status (must be `>= 16`) for functions with a status
    /// result; for functions without one the instance traps.
    Status(i32),
    /// Unconditionally trap the instance (resource abuse, host bug).
    Trap(String),
    /// A bounded host-side queue (releases, ...) is full: the instance traps
    /// with the dedicated reason `OXS-E0429` instead of growing host memory.
    QueueFull(String),
}

/// A host-to-guest callback ready for delivery (between calls only).
#[derive(Clone, Debug, PartialEq)]
pub struct CallbackEvent {
    /// IDL callback name, e.g. `OnChange`.
    pub callback: String,
    /// Closure pointer the guest passed when registering.
    pub closure: u32,
    /// The callback's parameters (at most one `Str`/`Bytes` of at most
    /// `HOST_PAYLOAD_MAX` bytes; others are dropped and counted).
    pub args: Vec<Value>,
}

/// One live capability object, owned by one instance.
pub trait Capability: Send {
    /// Execute interface function `func` with its IDL parameters (without the
    /// implicit capability handle and without the out-buffer). `Ok(None)` for
    /// `void` and `result<void>`; `Ok(Some(v))` for the value of `-> T` and
    /// `result<T>` (`Str`/`Bytes` for the out-buffer forms).
    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError>;

    /// Called before each guest entry (new "turn"): reset per-turn budgets
    /// such as log rate limits. There is no clock; a turn is the unit of rate.
    fn begin_turn(&mut self) {}

    /// Up to `max` callbacks to deliver now (the rest stay queued). Polled by
    /// [`crate::Runtime::pump`], never while the guest runs.
    fn take_events(&mut self, max: usize) -> Vec<CallbackEvent> {
        let _ = max;
        Vec::new()
    }

    /// Checked by [`crate::Runtime::pump`] right before delivering an event.
    /// Returning `false` drops the event without incrementing `dropped_events`
    /// (used when an async operation is cancelled after queueing its completion).
    fn is_event_valid(&mut self, _ev: &CallbackEvent) -> bool {
        true
    }

    /// At most `max` closure pointers whose registration the host dropped;
    /// the runtime calls `oxi_release` on each at a quiescent point (abi.md
    /// 5.3). The rest stay queued (queues must be bounded: see
    /// [`HostError::QueueFull`]).
    fn take_releases(&mut self, max: usize) -> Vec<u32> {
        let _ = max;
        Vec::new()
    }

    /// An operation of this capability is in flight and can complete from OUTSIDE the isolate network
    /// (timer, socket, file, process, a host-held channel end). The network deadlock rule (AS-80) never
    /// fires while any isolate reports this. Default `false`: a capability without asynchronous
    /// operations has nothing pending.
    fn has_external_pending(&self) -> bool {
        false
    }

    /// An operation of this capability that only other isolates of the network can complete (channel
    /// send/receive, an isolate's end) is in flight. Used to tell an idle isolate from a parked one.
    fn has_network_pending(&self) -> bool {
        false
    }

    /// Extra fuel the last `call` cost the host beyond the flat per-call and
    /// per-byte charges (e.g. subscribers notified). Read and reset by the
    /// runtime after every call.
    fn take_fuel_cost(&mut self) -> u64 {
        0
    }
}

/// Factory for [`Capability`] objects of one interface.
pub trait CapabilityProvider: Send + Sync {
    fn interface(&self) -> &Interface;
    /// A fresh capability for a new instance. Called while an instance is
    /// being built; if the build fails the object is dropped (it must undo
    /// any registration it made in shared state, i.e. clean up in `Drop`).
    fn instantiate(&self, ctx: &InstanceCtx) -> Box<dyn Capability>;
    /// The anonymous namespace `ns` can never be addressed again (its
    /// `Runtime` was dropped): free whatever the provider keeps for it.
    fn release_namespace(&self, ns: &str) {
        let _ = ns;
    }
    /// A handle value moved into a child isolate (stage 8.4, D-64): `ticket` is what a call of this capability
    /// parked for the move (`host:net` `detach`). Answers the provider the child gets for this interface, which
    /// holds exactly the moved value and nothing else; `None` when this provider parked no such ticket. A
    /// ticket is claimed at most once.
    fn claim_moved(&self, ticket: i32) -> Option<std::sync::Arc<dyn CapabilityProvider>> {
        let _ = ticket;
        None
    }
}

/// What a provider learns about the instance it serves.
#[derive(Clone, Debug)]
pub struct InstanceCtx {
    /// The runtime's identity (stable across `restart`/`reload`). Providers
    /// that keep persistent per-app data (the `state` store) key it by this.
    pub namespace: String,
    /// Per-instance seed for opaque handle values (see `Host::with_entropy`).
    pub seed: u64,
}

/// Which capabilities a runtime may be granted: a module whose manifest asks
/// for anything else is rejected with `OXS-E0400`.
#[derive(Clone, Debug)]
pub struct Grants(Option<Vec<String>>);

impl Grants {
    /// Everything registered on the host.
    pub fn all() -> Grants {
        Grants(None)
    }

    /// Only these import modules, e.g. `["host:log@1", "host:state@1"]`.
    pub fn only<I, S>(modules: I) -> Grants
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Grants(Some(modules.into_iter().map(Into::into).collect()))
    }

    pub fn none() -> Grants {
        Grants(Some(Vec::new()))
    }

    pub(crate) fn allows(&self, module_at_version: &str) -> bool {
        match &self.0 {
            None => true,
            Some(v) => v.iter().any(|m| m == module_at_version),
        }
    }
}
