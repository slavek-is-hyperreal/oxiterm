//! Frame emission and screen update traits.
//!
//! Defines the [`FrameSink`] trait used to write computed visual cell buffers
//! and accessibility documents to various output terminals.

use anyhow::Result;
use crate::render::buffer::CellBuffer;

/// A text field on screen, in whole screen cells (see [`FrameSink::send_text_fields`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextFieldRect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub focus: bool,
}

/// A semantic out-of-band notice for the client, raised by the event loop (not a picture).
///
/// Lives next to [`FrameSink`] (which names it in a signature) so it moves to the core with
/// it. The wire encoding is the sink's business (`oxiterm-server::web::encode_notice`); the
/// user-visible texts are not part of the variants, to keep the generic-message rule
/// (no enumeration oracle) in one place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientNotice {
    /// Navigation target not found / failed to load. Generic by design: no path, no reason.
    NavError,
    /// NAV rate limit hit (once per throttle episode).
    NavThrottle,
    /// Ask the client to open this (already validated http/https) URL.
    OpenUrl(String),
    /// Permanent app token changed (empty string = cleared).
    AppToken(String),
    /// Committed text exceeded the wire cap and was truncated.
    TextTruncated,
}

/// A sink representing an output channel for rendering frames (e.g. SSH session, raw terminal).
pub trait FrameSink: Send {
    /// Compares front and back buffers, sends the diff update to the output channel.
    ///
    /// Returns `Ok(true)` if frame drawing commands were actually transmitted.
    fn send_frame(&mut self, front: &CellBuffer, back: &CellBuffer) -> Result<bool>;

    /// Sends a display list instead of a cell diff (OxiUI phase 3). Sinks that do not
    /// support display lists return `Ok(false)` and the caller keeps using `send_frame`.
    ///
    /// Returns `Ok(true)` if a frame was actually transmitted.
    fn send_display_list(&mut self, _list: &crate::render::display_list::DisplayList) -> Result<bool> { Ok(false) }

    /// Writes plain line-oriented text for the `A5` teletype level (no escape sequences, no
    /// cursor addressing): a printed page, a prompt, an echo. Only sinks that talk to a
    /// terminal implement it; the default drops it and returns `Ok(false)`.
    ///
    /// Returns `Ok(true)` if the bytes were queued.
    fn send_teletype(&mut self, _bytes: &[u8]) -> Result<bool> { Ok(false) }

    /// Sends the ARIA-mirror JSON document (OxiUI phase 3c, wire tag `0x37`) that accompanies
    /// a display list. Sinks without such a channel ignore it and return `Ok(false)`.
    ///
    /// Returns `Ok(true)` if a message was actually transmitted (it is skipped when unchanged).
    fn send_a11y(&mut self, _json: &[u8]) -> Result<bool> { Ok(false) }

    /// Reports the text fields on screen (screen cells) to a web client that has no ARIA mirror
    /// (cell sessions, wire tag `0x38`), so a tap on a field can open the soft keyboard inside
    /// the gesture. Only the web transport implements it; the default drops it.
    ///
    /// Returns `Ok(true)` if a message was actually transmitted (skipped when unchanged).
    fn send_text_fields(&mut self, _fields: &[TextFieldRect]) -> Result<bool> { Ok(false) }

    /// Delivers a [`ClientNotice`]. Only the web transport has a notice channel; SSH and
    /// accessibility sinks keep the default and return `Ok(false)` (notice dropped).
    ///
    /// Returns `Ok(true)` if the notice was actually queued for the client.
    fn send_notice(&mut self, _notice: ClientNotice) -> Result<bool> { Ok(false) }

    /// Updates the accessibility tree or client document representation.
    fn update_document(&mut self, _doc: &crate::document::THTMLDocument) -> Result<()> { Ok(()) }

    /// Initializes and configures the output terminal environment.
    fn setup(&mut self) -> Result<()> { Ok(()) }

    /// Sends a clear screen sequence to the output terminal.
    fn clear_screen(&mut self) -> Result<()> { Ok(()) }

    /// Sends commands to clear existing graphics layout objects.
    fn clear_graphics(&mut self) -> Result<()> { Ok(()) }
}
