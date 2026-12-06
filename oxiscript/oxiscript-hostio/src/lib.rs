//! Native-only host capabilities of OxiScript (stage 8.IO): `host:clock@1` and, on Unix, `host:fs@1`, `host:proc@1` and `host:net@1`.
//!
//! This crate is linked by `oxi` and by nothing else. The playground, the browser bundle and OxiUI
//! page scripts never depend on it, so they cannot register these providers; a program that imports
//! `host:fs@1` or `host:clock@1` there is rejected at compile time (unknown module) and, as a
//! hand-built module, by the runtime (`OXS-E0400`: nothing registered). A test scans the manifests
//! of those crates (`tests/not_linked.rs`).
// One audited `unsafe` block, in `fdclean` (BA-IO2-02); a test counts them.
#![deny(unsafe_code)]
#![allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::doc_markdown, clippy::many_single_char_names, clippy::similar_names, clippy::too_many_lines)]

pub mod clock;
#[cfg(unix)]
pub mod fdclean;
#[cfg(unix)]
pub mod fs;
#[cfg(unix)]
pub mod net;
#[cfg(unix)]
pub mod proc;
#[cfg(unix)]
pub mod sandbox;

pub use clock::ClockProvider;
#[cfg(unix)]
pub use fs::{parse_grant, FsProvider, Grant};
#[cfg(unix)]
pub use net::{parse_connect_grant, parse_listen_grant, NetProvider};
#[cfg(unix)]
pub use proc::{parse_programs, ProcConfig, ProcProvider};
