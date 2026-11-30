//! Capabilities negotiation and terminal features probing.
//!
//! Sends escape queries to query terminal depth, graphics engines (Sixel/Kitty Gfx),
//! mouse protocols, and synchronizing escape codes.

use anyhow::Result;
use tracing::debug;
use russh::server::Session;
use russh::ChannelId;

pub use oxiterm_proto::style::{ArchaicLevel, ArchaicPolicy, ColorDepth, TerminalProfile};

/// Sends a primary Device Attributes (DA1) query sequence to probe basic capabilities.
pub fn send_da1_query(channel: ChannelId, session: &mut Session) -> Result<()> {
    debug!("Sending DA1 query to channel {:?}", channel);
    let _ = session.data(channel, b"\x1b[c".to_vec());
    Ok(())
}

/// Sends a test APC sequence to probe Kitty Graphics support.
///
/// Anchored by spec [S6-01]. Queries support by writing a tiny mock graphic.
pub fn probe_kitty_graphics(channel: ChannelId, session: &mut Session) -> Result<()> {
    debug!("Sending Kitty Graphics probe to channel {:?}", channel);
    let _ = session.data(channel, b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\".to_vec());
    Ok(())
}

/// Evaluates if the response sequence acknowledges Kitty Graphics capability.
///
/// Anchored by spec [S6-02].
pub fn parse_kitty_ack(buf: &[u8]) -> bool {
    let s = String::from_utf8_lossy(buf);
    s.starts_with("\x1b_G") && s.contains("OK")
}

/// Checks if the resolved terminal profile permits Sixel display output.
///
/// Anchored by spec [S6-03].
pub fn probe_sixel_support(profile: &TerminalProfile) -> bool {
    profile.supports_sixel
}

/// Requests the client shell terminal emulator to activate Kitty Keyboard protocol.
pub fn enable_kitty_protocol(channel: ChannelId, session: &mut Session) -> Result<()> {
    debug!("Enabling Kitty Keyboard Protocol on channel {:?}", channel);
    let _ = session.data(channel, b"\x1b[=1u".to_vec());
    Ok(())
}

/// Requests activation of SGR mouse event reporting with any-event motion tracking (1003h + 1006h).
/// Hover motion events are gated by the session's `EventThrottle` in `oxiterm-core`.
pub fn enable_sgr_mouse(channel: ChannelId, session: &mut Session) -> Result<()> {
    debug!("Enabling SGR Mouse Protocol with any-event tracking (1003h + 1006h) on channel {:?}", channel);
    let _ = session.data(channel, b"\x1b[?1006h".to_vec());
    let _ = session.data(channel, b"\x1b[?1003h".to_vec());
    Ok(())
}

/// Sends Begin Synchronized Update (BSU) escape sequence.
pub fn send_bsu(channel: ChannelId, session: &mut Session) -> Result<()> {
    let _ = session.data(channel, b"\x1b[?2026h".to_vec());
    Ok(())
}

/// Sends End Synchronized Update (ESU) escape sequence.
pub fn send_esu(channel: ChannelId, session: &mut Session) -> Result<()> {
    let _ = session.data(channel, b"\x1b[?2026l".to_vec());
    Ok(())
}

/// Issues an OSC sequence requesting unicode layout alignment.
pub fn send_unicode_version_osc(channel: ChannelId, session: &mut Session, version: u8) -> Result<()> {
    let osc = format!("\x1b]52;u;{version}\x1b\\");
    let _ = session.data(channel, osc.into_bytes());
    Ok(())
}

/// Triggers terminal capabilities probe queries sequence (default `A0` profile).
pub fn negotiate_capabilities(channel: ChannelId, session: &mut Session) -> Result<()> {
    negotiate_capabilities_for(channel, session, &TerminalProfile::default())
}

/// Triggers terminal capability probes appropriate for `profile.archaic_level`.
///
/// - `A0`: DA1 query, Kitty Graphics probe, SGR mouse tracking (`?1006h` + `?1003h`).
/// - `A1`: DA1 query, Kitty Graphics probe (only under `Auto`), SGR mouse tracking.
/// - `A2`: DA1 query, SGR mouse tracking (no Kitty probe).
/// - `A3`: DA1 query only under `Auto` (no mouse tracking requested, no Kitty probe).
/// - `A4`: no ANSI capability probes or mouse tracking sent (VT52-safe).
/// - `A5`: nothing is sent; the server never writes an escape sequence to a dumb terminal.
pub fn negotiate_capabilities_for(
    channel: ChannelId,
    session: &mut Session,
    profile: &TerminalProfile,
) -> Result<()> {
    match profile.archaic_level {
        ArchaicLevel::A0 => {
            send_da1_query(channel, session)?;
            probe_kitty_graphics(channel, session)?;
            enable_sgr_mouse(channel, session)?;
        }
        ArchaicLevel::A1 => {
            send_da1_query(channel, session)?;
            if profile.archaic_policy == ArchaicPolicy::Auto {
                probe_kitty_graphics(channel, session)?;
            }
            enable_sgr_mouse(channel, session)?;
        }
        ArchaicLevel::A2 => {
            send_da1_query(channel, session)?;
            enable_sgr_mouse(channel, session)?;
        }
        ArchaicLevel::A3 => {
            if profile.archaic_policy == ArchaicPolicy::Auto {
                send_da1_query(channel, session)?;
            }
        }
        // A4 (VT52) and A5 (dumb): no probe, no mode request, nothing a plain terminal could echo.
        ArchaicLevel::A4 | ArchaicLevel::A5 => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_xterm_da1() {
        let mut profile = TerminalProfile::default();
        profile.parse_da1_response(b"\x1b[?64;1;2;6;9;15;22c");
        assert!(profile.supports_sgr_mouse);
        assert_eq!(profile.color_depth, ColorDepth::TrueColor);
        assert!(!profile.supports_sixel);
        assert!(!profile.supports_kitty_gfx);
    }

    #[test]
    fn test_iterm2_da1() {
        let mut profile = TerminalProfile::default();
        profile.parse_da1_response(b"\x1b[?63;1;2;4;10;15;22c");
        assert!(profile.supports_sgr_mouse);
        assert!(profile.supports_sixel);
        assert!(!profile.supports_kitty_gfx);
    }

    #[test]
    fn test_wezterm_da1() {
        let mut profile = TerminalProfile::default();
        profile.parse_da1_response(b"\x1b[?65;1;9c");
        assert!(profile.supports_sgr_mouse);
        assert!(!profile.supports_sixel);
    }

    #[test]
    fn test_dec_vt340_da1() {
        let mut profile = TerminalProfile::default();
        profile.parse_da1_response(b"\x1b[?63;1;2;4c");
        assert!(profile.supports_sixel);
    }

    #[test]
    fn test_kitty_graphics_apc_ack() {
        let mut profile = TerminalProfile::default();
        profile.parse_da1_response(b"\x1b_Gi=31;OK\x1b\\");
        assert!(profile.supports_kitty_gfx);
        assert!(parse_kitty_ack(b"\x1b_Gi=31;OK\x1b\\"));
    }

    #[test]
    fn test_archaic_vt100_and_vt52_da1_and_o25() {
        let mut vt100 = TerminalProfile::default();
        vt100.resolve_archaic(Some("vt100"), None, ArchaicPolicy::Auto);
        assert_eq!(vt100.archaic_level, ArchaicLevel::A3);
        assert!(!vt100.archaic_level.allows_mouse());
        assert!(!vt100.archaic_level.allows_graphics());

        let mut forced = TerminalProfile::default();
        forced.resolve_archaic(Some("xterm-kitty"), Some("truecolor"), ArchaicPolicy::Forced(ArchaicLevel::A4));
        assert_eq!(forced.archaic_level, ArchaicLevel::A4);
        assert!(!forced.archaic_level.allows_mouse());
        forced.parse_da1_response(b"\x1b_Gi=31;OK\x1b\\\x1b[?65;1;9c");
        assert_eq!(forced.archaic_level, ArchaicLevel::A4);
        assert!(!forced.supports_sgr_mouse);
        assert!(!forced.supports_kitty_gfx);
    }
}
