//! Protocol and core data types for the OxiTerm framework.
//!
//! This module defines the DOM tree structures, the ANSI-based styling system,
//! and representations for terminal input events (keyboard, mouse).

#![allow(
    clippy::doc_markdown,
    clippy::struct_excessive_bools,
    clippy::too_many_lines
)]

pub mod dom;
pub mod style;
pub mod input;
pub mod pathsafe;
pub mod riv;
pub mod stream;

pub use dom::{Node, NodeId, NodeTag, NodeAttributes};
pub use style::{
    AnsiColor, ArchaicLevel, ArchaicPolicy, BorderChars, BorderStyle, ColorDepth, ComputedStyle,
    TerminalProfile,
};
pub use input::{InputEvent, KeyEvent, KeyKind, KeyModifiers, MouseInput, MouseButton, MouseAction};
pub use pathsafe::is_within_base;
