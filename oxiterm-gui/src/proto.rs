//! Wire messages of the display-list protocol (docs/ARCHITECTURE.md section 7b), byte for byte
//! what the browser client (`oxiterm-server/assets/index.html`, `?gui=1`) sends and accepts.

use std::io::Read;

use oxiterm_renderer::render::display_list::DisplayList;
use oxiterm_renderer::render::wire;

/// `0x12` capability byte of the GUI client: bit 0 display list, bit 1 wire v3, bit 3 text commit.
pub const CAPS_GUI: u8 = 0x0b;
/// Upper bound of an inflated `0x36` payload. A hostile `wss://` server must not be able to make
/// the client allocate without limit (a zlib bomb).
pub const MAX_INFLATED: usize = 32 * 1024 * 1024;

pub const MOD_SHIFT: u8 = 1;
pub const MOD_CTRL: u8 = 2;
pub const MOD_ALT: u8 = 4;

pub const BTN_LEFT: u8 = 0;
pub const BTN_MIDDLE: u8 = 1;
pub const BTN_RIGHT: u8 = 2;
pub const BTN_WHEEL_UP: u8 = 3;
pub const BTN_WHEEL_DOWN: u8 = 4;
/// "No button": hover moves.
pub const BTN_NONE: u8 = 5;

pub const ACT_PRESS: u8 = 0;
pub const ACT_RELEASE: u8 = 1;
pub const ACT_MOVE: u8 = 2;

/// `0x12 <caps>`.
pub fn caps() -> Vec<u8> {
    vec![0x12, CAPS_GUI]
}

/// `0x10 <cols:u16le> <rows:u16le>`.
pub fn resize(cols: u16, rows: u16) -> Vec<u8> {
    let c = cols.to_le_bytes();
    let r = rows.to_le_bytes();
    vec![0x10, c[0], c[1], r[0], r[1]]
}

/// `0x11 <mobile>`.
pub fn viewport(mobile: bool) -> Vec<u8> {
    vec![0x11, u8::from(mobile)]
}

/// `0x31 <utf8 page>`: navigate to a page (the web client sends it after the handshake when the
/// address has a `page` parameter).
pub fn navigate(page: &str) -> Vec<u8> {
    let mut v = vec![0x31];
    v.extend_from_slice(page.as_bytes());
    v
}

/// The app-token APC (`ESC _ A <token> ESC \`).
pub fn app_token(token: &str) -> Vec<u8> {
    let mut v = vec![0x1b, 0x5f, 0x41];
    v.extend_from_slice(token.as_bytes());
    v.extend_from_slice(&[0x1b, 0x5c]);
    v
}

/// `0x01 <codepoint:u32le> <flags>`: one key press.
pub fn key(codepoint: u32, flags: u8) -> Vec<u8> {
    let c = codepoint.to_le_bytes();
    vec![0x01, c[0], c[1], c[2], c[3], flags]
}

/// `0x04 <utf8>`: committed text (IME, paste), capped at 64 KiB on a char boundary like the server.
pub fn text_commit(text: &str) -> Vec<u8> {
    let mut end = text.len().min(65536);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut v = vec![0x04];
    v.extend_from_slice(&text.as_bytes()[..end]);
    v
}

/// `0x03 <x:f32le> <y:f32le> <button> <action> <flags>`: fractional pointer, 0-based cell units.
pub fn pointer(x: f32, y: f32, button: u8, action: u8, flags: u8) -> Vec<u8> {
    let mut v = Vec::with_capacity(12);
    v.push(0x03);
    v.extend_from_slice(&x.to_le_bytes());
    v.extend_from_slice(&y.to_le_bytes());
    v.extend_from_slice(&[button, action, flags]);
    v
}

/// A token goes inside `ESC _ A ... ESC \\`: printable ASCII only, no ESC, bounded length.
pub fn valid_token(t: &str) -> bool {
    !t.is_empty() && t.len() <= 512 && t.bytes().all(|b| (0x21..0x7f).contains(&b))
}

/// A message from the server, as far as a thin client cares.
#[derive(Debug)]
pub enum ServerMsg {
    /// `0x36`: a new display list.
    List(Box<DisplayList>),
    /// `0xFF`: the server ended the session (idle death or replaced).
    Gone(u8),
    /// `0x35`: the server issued (or, empty, revoked) an app token. Already validated by
    /// [`valid_token`].
    Token(String),
    /// Everything else (`0x20`/`0x21` media, `0x30` announce, `0x32`..`0x35` notices, `0x37` ARIA).
    Ignored,
}

/// Decodes one binary WebSocket message.
pub fn parse_server(bytes: &[u8]) -> Result<ServerMsg, String> {
    match bytes.first() {
        Some(0x36) => {
            let mut out = Vec::new();
            let mut dec = flate2::read::ZlibDecoder::new(&bytes[1..]).take(MAX_INFLATED as u64 + 1);
            dec.read_to_end(&mut out).map_err(|e| format!("0x36: inflate: {e}"))?;
            if out.len() > MAX_INFLATED {
                return Err(format!("0x36: inflated payload exceeds {MAX_INFLATED} bytes"));
            }
            let list = wire::decode(&out).map_err(|e| format!("0x36: decode: {e}"))?;
            Ok(ServerMsg::List(Box::new(list)))
        }
        Some(0x35) => match std::str::from_utf8(&bytes[1..]) {
            Ok(t) if t.is_empty() || valid_token(t) => Ok(ServerMsg::Token(t.to_string())),
            _ => Ok(ServerMsg::Ignored),
        },
        Some(0xFF) => Ok(ServerMsg::Gone(bytes.get(1).copied().unwrap_or(0))),
        _ => Ok(ServerMsg::Ignored),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn handshake_bytes_match_the_web_client() {
        assert_eq!(caps(), [0x12, 0x0b]);
        assert_eq!(resize(80, 24), [0x10, 80, 0, 24, 0]);
        assert_eq!(resize(300, 513), [0x10, 44, 1, 1, 2]);
        assert_eq!(viewport(true), [0x11, 1]);
        assert_eq!(key(0xF700, 0), [0x01, 0x00, 0xF7, 0, 0, 0]);
        assert_eq!(pointer(1.5, -1.0, 5, 2, 0).len(), 12);
        assert_eq!(&pointer(1.5, -1.0, 5, 2, 0)[..5], &[0x03, 0, 0, 0xC0, 0x3F]);
    }

    #[test]
    fn list_roundtrip_and_zlib_bomb_cap() {
        let list = DisplayList::new();
        let raw = wire::encode(&list);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&raw).unwrap();
        let mut msg = vec![0x36];
        msg.extend(z.finish().unwrap());
        assert!(matches!(parse_server(&msg), Ok(ServerMsg::List(_))));

        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&vec![0u8; MAX_INFLATED + 1024]).unwrap();
        let mut bomb = vec![0x36];
        bomb.extend(z.finish().unwrap());
        assert!(parse_server(&bomb).is_err());
        assert!(matches!(parse_server(&[0x37, b'{']), Ok(ServerMsg::Ignored)));
        assert!(matches!(parse_server(&[0xFF, 1]), Ok(ServerMsg::Gone(1))));
        assert!(parse_server(&[0x36, 1, 2, 3]).is_err());
    }
}
