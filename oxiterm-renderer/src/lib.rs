//! Rendering and layout engine for OxiTerm.
//!
//! Handles building and defragmenting the DOM tree (arena allocation),
//! parsing THTML templates and TCSS stylesheets, computing flexbox layouts via Taffy,
//! and generating optimized ANSI screen update sequences.

#![allow(clippy::all, clippy::pedantic)]

pub mod arena;
pub mod document;
pub mod parser;
pub mod render;
pub mod layout;
pub mod diagram;
pub mod text;
pub mod font;
pub mod table;
pub mod chart;

pub use arena::NodeArena;
pub use document::{ScriptTag, THTMLDocument};
pub use render::buffer::{CellBuffer, DoubleBuffer};
pub use render::diff::{DiffEngine, AnsiCommand};
pub use render::emitter::{ClientNotice, FrameSink, TextFieldRect};
pub use layout::types::{HitTester, LayoutResult, Rect};
pub use layout::engine::{LayoutEngine, LayoutPhase, LayoutStats};
