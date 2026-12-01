//! `oxiterm-gui`: the OxiUI native window in thin-client mode (roadmap 5.3 and 5.4).
//!
//! Layers, each testable without the one below:
//! * [`proto`]: wire messages, byte for byte what the browser client sends and accepts;
//! * [`input`]: native pointer/wheel/key primitives to wire messages, physical pixels to cells;
//! * [`net`]: the WebSocket thread (`ws://`, `wss://`);
//! * [`client`]: grid size from window size and DPI scale, latest display list;
//! * [`app`]: the winit window and the `oxiterm-gpu` swapchain painter.

pub mod app;
pub mod client;
pub mod input;
pub mod net;
pub mod proto;
pub mod token;
