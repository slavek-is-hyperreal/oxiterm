//! Visual rendering, cell double-buffering, and terminal display protocols.
//!
//! Includes buffer allocation, character cell manipulation, terminal drawing diffs,
//! and kitty/sixel graphics protocol emitters.

pub mod archaic;
pub mod buffer;
pub mod build;
pub mod cell_sink;
pub mod display_list;
pub mod diff;
pub mod unicode;
pub mod emitter;
pub mod renderer;
pub mod kitty;
pub mod sixel;
pub mod rive;
pub mod cache;
pub mod canvas;
pub mod wire;
