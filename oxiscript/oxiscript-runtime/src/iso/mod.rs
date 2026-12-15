//! Isolates and channels (stage 8.4, part 1): the deterministic executor, `host:iso`, `host:tx`,
//! `host:rx`, the choice log and the deadlock trap.
//!
//! * An **isolate** is a [`crate::Runtime`] (its own wasmi instance, memory, fuel and limits).
//! * A **channel** has a declared capacity and carries copied byte blocks; the sending end is the
//!   capability `host:tx@1`, the receiving end `host:rx@1`; moving an end into an isolate (`start_begin`)
//!   moves the capability (the parent's end then answers `Denied`).
//! * A **network** ([`Network`]) is the root isolate plus everything it started. An [`Executor`] runs
//!   it; [`DetExecutor`] is the deterministic single-threaded one (`--sched=det`). The parallel
//!   executor of task T4 implements the same trait (`executor.rs` is the contract).
//! * Explicit choices (`try_send`) go to the [`ChoiceLog`]; `oxi run --replay LOG` forces them back.
//! * A network in which every isolate waits and nothing outside can wake it ends with `OXS-E0880` and a
//!   report of who waits on what ([`DeadlockReport`]); never a timeout (AS-80).
//!
//! Spec: `docs/stages/8.4a/async-spec.md` sections 9 and 10; stage notes `docs/stages/8.4/`.

#![allow(clippy::wildcard_imports, clippy::must_use_candidate, clippy::missing_errors_doc, clippy::missing_panics_doc, clippy::return_self_not_must_use, clippy::module_name_repetitions)]

mod caps;
pub mod choice;
pub mod executor;
mod network;
mod report;
pub(crate) mod state;

pub use choice::{ChoiceEntry, ChoiceKind, ChoiceLog};
pub use executor::{DetExecutor, Executor, SchedOrder, TurnOutcome};
pub use network::{
    bundled_interfaces, isolate_entry_names, manifest_needs, ChannelSummary, DeadlockReport, EntryDef, External, IsolateError, IsolateFailure, IsolateSummary, NetLimits, PrunedSummary,
    Network, NetworkConfig, NoExternal, Outcome, Stall, StopReason, SystemExternal, VirtualExternal, CODE_DEADLOCK, CODE_ISOLATE_FAILED, IDLE_SHARE_DIV, ISOLATES_SECTION,
    RESULT_EXPORT,
};
pub use state::{
    IsoPath, RX_CLOSED, RX_END, ISO_BAD_ENTRY, ISO_CANCELLED, ISO_LIMIT, ISO_OUT_OF_FUEL, ISO_OUT_OF_MEMORY, ISO_TIME_LIMIT, ISO_TRAPPED, RX_LIMIT, RX_NOT_READY, RX_TRUNCATED, TX_BUSY,
    TX_CLOSED, TX_LIMIT, TX_OVERFLOW,
};
