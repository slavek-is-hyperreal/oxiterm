//! Linux evdev records to the web protocol's input messages (OxiDE runner, Stage 7.2b).
//!
//! Pure: no device access, no libc. The runner reads `struct input_event` records from
//! `/dev/input/event*`, [`parse_records`] cuts them into [`RawEvent`]s and [`InputMapper`] turns
//! them into the same byte messages the browser client sends (`0x01` key, `0x03` fractional
//! pointer), so the core cannot tell this input from a web session's. Unit-tested with recorded
//! event sequences.
//!
//! Coordinates: the pointer lives in screen pixels; a message carries
//! `(px - surface origin) / cell size` in 0-based fractional cells, the exact inverse of the
//! rasterizer's `x_cells * cell_px` (the rasterizer's unrounded 9.6 x 20 px cell, not the
//! browser's rounded one).

// ---- event codes (linux/input-event-codes.h) -----------------------------------------------

pub const EV_SYN: u16 = 0;
pub const EV_KEY: u16 = 1;
pub const EV_REL: u16 = 2;
pub const EV_ABS: u16 = 3;
pub const SYN_REPORT: u16 = 0;
pub const REL_X: u16 = 0;
pub const REL_Y: u16 = 1;
pub const REL_WHEEL: u16 = 8;
pub const ABS_X: u16 = 0;
pub const ABS_Y: u16 = 1;
pub const BTN_LEFT: u16 = 0x110;
pub const BTN_RIGHT: u16 = 0x111;
pub const BTN_MIDDLE: u16 = 0x112;
pub const BTN_TOUCH: u16 = 0x14a;
pub const BTN_TOOL_FINGER: u16 = 0x145;
pub const KEY_ESC: u16 = 1;
pub const KEY_Q: u16 = 16;
pub const KEY_A: u16 = 30;
pub const KEY_ENTER: u16 = 28;
pub const KEY_SPACE: u16 = 57;
/// `KEY_MAX + 1`: key codes at or above this are not keys and are ignored.
pub const KEY_CNT: usize = 0x300;

/// One decoded evdev record (`input_event` without the timestamp).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawEvent {
    pub ty: u16,
    pub code: u16,
    pub value: i32,
}

impl RawEvent {
    pub const fn new(ty: u16, code: u16, value: i32) -> Self {
        Self { ty, code, value }
    }
    pub const fn key(code: u16, value: i32) -> Self {
        Self::new(EV_KEY, code, value)
    }
    pub const fn syn() -> Self {
        Self::new(EV_SYN, SYN_REPORT, 0)
    }
}

/// Size of the kernel's `struct input_event` for a user space whose `unsigned long` is
/// `long_bytes` wide: a `timeval` of two longs, then `u16 type, u16 code, i32 value`. 16 bytes on
/// 32-bit (also on musl's 64-bit `time_t`: the kernel record keeps the native layout), 24 on
/// x86_64. Never use libc's `input_event`: its layout follows `time_t`, not the kernel.
pub const fn record_size(long_bytes: usize) -> usize {
    2 * long_bytes + 8
}

/// Cuts a byte buffer into records. A trailing partial record is ignored (the caller reads whole
/// records from a device, so this only happens on a hand-made buffer).
pub fn parse_records(buf: &[u8], long_bytes: usize) -> Vec<RawEvent> {
    let sz = record_size(long_bytes);
    let tail = 2 * long_bytes;
    buf.chunks_exact(sz)
        .map(|r| {
            let t = &r[tail..];
            RawEvent {
                ty: u16::from_le_bytes([t[0], t[1]]),
                code: u16::from_le_bytes([t[2], t[3]]),
                value: i32::from_le_bytes([t[4], t[5], t[6], t[7]]),
            }
        })
        .collect()
}

// ---- keymaps -------------------------------------------------------------------------------

/// Keyboard layout of the character keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Keymap {
    #[default]
    Us,
    /// US plus the Polish "programmer" AltGr letters (AltGr+a = a-ogonek, ...).
    Pl,
}

impl Keymap {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "us" => Some(Self::Us),
            "pl" => Some(Self::Pl),
            _ => None,
        }
    }
}

const US_PLAIN: [(u16, &str); 4] = [(2, "1234567890-="), (16, "qwertyuiop[]"), (30, "asdfghjkl;'`"), (44, "\\zxcvbnm,./")];
const US_SHIFT: [(u16, &str); 4] = [(2, "!@#$%^&*()_+"), (16, "QWERTYUIOP{}"), (30, "ASDFGHJKL:\"~"), (44, "|ZXCVBNM<>?")];

/// The character of a US-layout key, unshifted or shifted. Row starts are the Linux key codes of
/// the first key of each row; the home row is 30..=41 but `\` is 43 and `z` row starts at 44.
fn us_char(code: u16, shift: bool) -> Option<char> {
    let table = if shift { &US_SHIFT } else { &US_PLAIN };
    // Row layout in key codes: 2..=13 digits, 16..=27 qwerty, 30..=41 asdf, 43..=53 (backslash, z row).
    let (start, row) = match code {
        2..=13 => (2, table[0].1),
        16..=27 => (16, table[1].1),
        30..=41 => (30, table[2].1),
        43 => return table[3].1.chars().next(),
        44..=53 => (44, &table[3].1[1..]),
        _ => return None,
    };
    row.chars().nth(usize::from(code - start))
}

fn pl_altgr(code: u16, shift: bool) -> Option<char> {
    let c = match code {
        30 => ('ą', 'Ą'),
        46 => ('ć', 'Ć'),
        18 => ('ę', 'Ę'),
        38 => ('ł', 'Ł'),
        49 => ('ń', 'Ń'),
        24 => ('ó', 'Ó'),
        31 => ('ś', 'Ś'),
        45 => ('ź', 'Ź'),
        44 => ('ż', 'Ż'),
        _ => return None,
    };
    Some(if shift { c.1 } else { c.0 })
}

// ---- mapper --------------------------------------------------------------------------------

/// What an evdev device reports, found at discovery time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Keyboard,
    /// Mouse or touchpad in relative mode (`REL_X`/`REL_Y`).
    Relative,
    /// Touchscreen or tablet: absolute `ABS_X`/`ABS_Y` in these `(min, max)` ranges.
    Absolute { x: (i32, i32), y: (i32, i32) },
    /// Touchpad reporting absolute finger positions: used like a relative device (finger travel
    /// across the whole pad = travel across the whole screen), the pad's buttons click (tap-to-click is not implemented).
    Touchpad { x: (i32, i32), y: (i32, i32) },
}

/// Where the page sits on the screen and how big a cell is, in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub screen_w: u32,
    pub screen_h: u32,
    /// Top-left of the page surface on the screen.
    pub origin_x: u32,
    pub origin_y: u32,
    pub page_w: u32,
    pub page_h: u32,
    /// Cell size in px (`Rasterizer::cell_px`).
    pub cell_w: f64,
    pub cell_h: f64,
}

/// What the mapper asks the runner to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    /// One message of the web input protocol, for `LocalSession::input`.
    Wire(Vec<u8>),
    /// Esc or Ctrl+Q.
    Quit,
}

/// Hover and drag moves are sent at most this often (the web client's `MOVE_THROTTLE_MS`).
pub const MOVE_THROTTLE_MS: f64 = 16.0;
const BTN_NONE: u8 = 5;

#[derive(Debug)]
pub struct InputMapper {
    geo: Geometry,
    keymap: Keymap,
    /// Pointer position, screen px.
    px: f64,
    py: f64,
    moved: bool,
    /// Last sent position (cells), for the 0.05-cell dedupe the web client applies.
    last_sent: Option<(f32, f32)>,
    last_move_at: f64,
    pending_move: bool,
    shift: bool,
    ctrl: bool,
    alt: bool,
    altgr: bool,
    caps: bool,
    /// Keys whose press this mapper saw (codes below `KEY_CNT`): a release or autorepeat of a key
    /// pressed before the device was opened (the Enter that started `oxide`) is ignored.
    held: [u64; KEY_CNT / 64],
    /// Button held (wire code) and whether its press was dropped (outside the page).
    down: Option<u8>,
    press_dropped: bool,
    /// Absolute devices: last raw axis values.
    abs_x: Option<i32>,
    abs_y: Option<i32>,
    abs_touch: bool,
    /// Touchpad: last finger position of the current touch.
    tp_last: (Option<i32>, Option<i32>),
    out: Vec<Out>,
}

impl InputMapper {
    pub fn new(geo: Geometry, keymap: Keymap) -> Self {
        let mut m = Self {
            px: f64::from(geo.origin_x) + f64::from(geo.page_w) / 2.0,
            py: f64::from(geo.origin_y) + f64::from(geo.page_h) / 2.0,
            geo,
            keymap,
            moved: false,
            last_sent: None,
            last_move_at: f64::NEG_INFINITY,
            pending_move: false,
            shift: false,
            ctrl: false,
            alt: false,
            altgr: false,
            caps: false,
            held: [0; KEY_CNT / 64],
            down: None,
            press_dropped: false,
            abs_x: None,
            abs_y: None,
            abs_touch: false,
            tp_last: (None, None),
            out: Vec::new(),
        };
        // The page centre rounds onto the pixel past a 1-px screen: start on the screen too.
        m.clamp();
        m
    }

    /// The pointer position in screen px (for drawing the cursor).
    pub fn pointer(&self) -> (i32, i32) {
        (self.px.round() as i32, self.py.round() as i32)
    }

    /// Feeds one record from a device of `kind` at host time `now_ms`; returns what to do.
    pub fn feed(&mut self, kind: DeviceKind, ev: RawEvent, now_ms: f64) -> Vec<Out> {
        match (kind, ev.ty) {
            (DeviceKind::Keyboard, EV_KEY) => self.key(ev.code, ev.value),
            (DeviceKind::Keyboard, _) => {}
            (_, EV_REL) => self.rel(ev),
            (_, EV_ABS) => self.abs(kind, ev),
            (DeviceKind::Touchpad { .. }, EV_KEY) if ev.code == BTN_TOUCH || ev.code == BTN_TOOL_FINGER => self.tp_last = (None, None),
            (_, EV_KEY) => self.button(ev.code, ev.value, now_ms),
            (_, EV_SYN) if ev.code == SYN_REPORT => self.sync(now_ms),
            _ => {}
        }
        std::mem::take(&mut self.out)
    }

    /// Sends a throttled-away trailing move once the throttle window has passed.
    pub fn flush(&mut self, now_ms: f64) -> Vec<Out> {
        if self.pending_move && now_ms - self.last_move_at >= MOVE_THROTTLE_MS {
            self.send_move(now_ms);
        }
        std::mem::take(&mut self.out)
    }

    /// Milliseconds until [`flush`](Self::flush) has something to send (`None` = nothing pending).
    pub fn next_flush_ms(&self, now_ms: f64) -> Option<f64> {
        self.pending_move.then(|| (MOVE_THROTTLE_MS - (now_ms - self.last_move_at)).max(0.0))
    }

    // -- pointer --

    fn clamp(&mut self) {
        self.px = self.px.clamp(0.0, f64::from(self.geo.screen_w.saturating_sub(1)));
        self.py = self.py.clamp(0.0, f64::from(self.geo.screen_h.saturating_sub(1)));
    }

    fn rel(&mut self, ev: RawEvent) {
        match ev.code {
            REL_X => self.px += f64::from(ev.value),
            REL_Y => self.py += f64::from(ev.value),
            REL_WHEEL => {
                // One notch per detent: wheel up = 3, down = 4 (web codes), press + release.
                let b = if ev.value > 0 { 3 } else { 4 };
                for _ in 0..ev.value.unsigned_abs().min(8) {
                    for action in [0, 1] {
                        self.push_pointer(b, action);
                    }
                }
                return;
            }
            _ => return,
        }
        self.clamp();
        self.moved = true;
    }

    fn abs(&mut self, kind: DeviceKind, ev: RawEvent) {
        if let DeviceKind::Touchpad { x, y } = kind {
            let per_px = |(lo, hi): (i32, i32), size: u32| f64::from(size) / f64::from(hi.saturating_sub(lo).max(1));
            match ev.code {
                ABS_X => {
                    if let Some(l) = self.tp_last.0 {
                        // f64 difference: two raw i32 samples may be farther apart than i32 holds.
                        self.px += (f64::from(ev.value) - f64::from(l)) * per_px(x, self.geo.screen_w);
                        self.moved = true;
                    }
                    self.tp_last.0 = Some(ev.value);
                }
                ABS_Y => {
                    if let Some(l) = self.tp_last.1 {
                        self.py += (f64::from(ev.value) - f64::from(l)) * per_px(y, self.geo.screen_h);
                        self.moved = true;
                    }
                    self.tp_last.1 = Some(ev.value);
                }
                _ => {}
            }
            self.clamp();
            return;
        }
        let DeviceKind::Absolute { x, y } = kind else { return };
        let scale = |v: i32, (lo, hi): (i32, i32), size: u32| {
            let span = f64::from(hi.saturating_sub(lo).max(1));
            f64::from(v.saturating_sub(lo)) / span * f64::from(size.saturating_sub(1))
        };
        match ev.code {
            ABS_X => {
                self.abs_x = Some(ev.value);
                self.px = scale(ev.value, x, self.geo.screen_w);
            }
            ABS_Y => {
                self.abs_y = Some(ev.value);
                self.py = scale(ev.value, y, self.geo.screen_h);
            }
            _ => return,
        }
        self.clamp();
        self.moved = true;
    }

    fn button(&mut self, code: u16, value: i32, now_ms: f64) {
        let b = match code {
            BTN_LEFT | BTN_TOUCH => 0,
            BTN_MIDDLE => 1,
            BTN_RIGHT => 2,
            _ => return,
        };
        if code == BTN_TOUCH {
            self.abs_touch = value != 0;
        }
        match value {
            1 if self.down.is_none() => {
                // The position of a touch tap arrives in the same report as the touch: let the
                // coordinates settle first when a move is pending.
                if self.moved {
                    self.moved = false;
                    self.send_move(now_ms);
                }
                self.down = Some(b);
                self.press_dropped = !self.inside();
                if !self.press_dropped {
                    self.push_pointer(b, 0);
                }
            }
            0 if self.down == Some(b) => {
                self.down = None;
                if !std::mem::take(&mut self.press_dropped) {
                    // A release outside the page is still delivered (clamped) so no press sticks.
                    self.push_pointer(b, 1);
                }
            }
            _ => {}
        }
    }

    fn inside(&self) -> bool {
        let (x, y) = (self.px, self.py);
        x >= f64::from(self.geo.origin_x)
            && y >= f64::from(self.geo.origin_y)
            && x < f64::from(self.geo.origin_x + self.geo.page_w)
            && y < f64::from(self.geo.origin_y + self.geo.page_h)
    }

    /// Pointer position in 0-based fractional cells, clamped into the page.
    fn cell_pos(&self) -> (f32, f32) {
        let x = (self.px - f64::from(self.geo.origin_x)).clamp(0.0, f64::from(self.geo.page_w));
        let y = (self.py - f64::from(self.geo.origin_y)).clamp(0.0, f64::from(self.geo.page_h));
        ((x / self.geo.cell_w) as f32, (y / self.geo.cell_h) as f32)
    }

    fn push_pointer(&mut self, button: u8, action: u8) {
        let (x, y) = self.cell_pos();
        let flags = u8::from(self.shift) | (u8::from(self.ctrl) << 1) | (u8::from(self.alt) << 2);
        let mut m = Vec::with_capacity(12);
        m.push(0x03);
        m.extend_from_slice(&x.to_le_bytes());
        m.extend_from_slice(&y.to_le_bytes());
        m.extend_from_slice(&[button, action, flags]);
        self.out.push(Out::Wire(m));
        if action == 2 {
            self.last_sent = Some((x, y));
        }
    }

    fn sync(&mut self, now_ms: f64) {
        if !self.moved {
            return;
        }
        self.moved = false;
        if now_ms - self.last_move_at >= MOVE_THROTTLE_MS {
            self.send_move(now_ms);
        } else {
            self.pending_move = true;
        }
    }

    fn send_move(&mut self, now_ms: f64) {
        self.pending_move = false;
        let (x, y) = self.cell_pos();
        if let Some((lx, ly)) = self.last_sent {
            if (x - lx).abs() < 0.05 && (y - ly).abs() < 0.05 {
                return;
            }
        }
        if self.down.is_none() && !self.inside() {
            // Hover outside the page: nothing to hover.
            return;
        }
        self.last_move_at = now_ms;
        let button = self.down.unwrap_or(BTN_NONE);
        self.push_pointer(button, 2);
    }

    // -- keyboard --

    fn key(&mut self, code: u16, value: i32) {
        let idx = usize::from(code);
        if idx >= KEY_CNT {
            return;
        }
        let (word, mask) = (idx / 64, 1u64 << (idx % 64));
        let seen = self.held[word] & mask != 0;
        match value {
            1 => self.held[word] |= mask,
            0 if seen => self.held[word] &= !mask,
            // Release or autorepeat of a key pressed before we were listening.
            _ if !seen => return,
            _ => {}
        }
        let down = value != 0;
        match code {
            42 | 54 => self.shift = down,
            29 | 97 => self.ctrl = down,
            56 => self.alt = down,
            100 => self.altgr = down,
            58 if value == 1 => self.caps = !self.caps,
            _ => {}
        }
        if value == 0 {
            return;
        }
        if code == KEY_ESC || (code == KEY_Q && self.ctrl) {
            self.out.push(Out::Quit);
            return;
        }
        let Some(cp) = self.codepoint(code) else { return };
        let flags = u8::from(self.shift) | (u8::from(self.ctrl) << 1) | (u8::from(self.alt) << 2);
        let mut m = vec![0x01];
        m.extend_from_slice(&(cp as u32).to_le_bytes());
        m.push(flags);
        self.out.push(Out::Wire(m));
    }

    fn codepoint(&self, code: u16) -> Option<char> {
        Some(match code {
            14 => '\u{8}',
            15 => '\t',
            28 | 96 => '\r',
            57 => ' ',
            111 => '\u{7f}',
            103 => '\u{F700}',
            108 => '\u{F701}',
            106 => '\u{F702}',
            105 => '\u{F703}',
            104 => '\u{F72E}',
            109 => '\u{F72D}',
            102 => '\u{F729}',
            107 => '\u{F72B}',
            98 => '/',
            55 => '*',
            74 => '-',
            78 => '+',
            83 => '.',
            71..=73 => char::from(b'7' + (code - 71) as u8),
            75..=77 => char::from(b'4' + (code - 75) as u8),
            79..=81 => char::from(b'1' + (code - 79) as u8),
            82 => '0',
            _ => {
                if self.keymap == Keymap::Pl && self.altgr {
                    // Caps Lock flips the case of the Polish letters too.
                    if let Some(c) = pl_altgr(code, self.shift != self.caps) {
                        return Some(c);
                    }
                }
                let c = us_char(code, self.shift)?;
                // Caps Lock flips the case of letters only.
                if self.caps && c.is_ascii_alphabetic() {
                    if self.shift { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() }
                } else {
                    c
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GEO: Geometry = Geometry {
        screen_w: 1024,
        screen_h: 600,
        origin_x: 8,
        origin_y: 0,
        page_w: 1008,
        page_h: 600,
        cell_w: 9.6,
        cell_h: 20.0,
    };

    fn rec(long: usize, ty: u16, code: u16, value: i32) -> Vec<u8> {
        let mut v = vec![0u8; 2 * long];
        v.extend_from_slice(&ty.to_le_bytes());
        v.extend_from_slice(&code.to_le_bytes());
        v.extend_from_slice(&value.to_le_bytes());
        v
    }

    #[test]
    fn records_parse_on_32_and_64_bit_layouts() {
        for long in [4usize, 8] {
            let mut buf = rec(long, EV_KEY, 28, 1);
            buf.extend(rec(long, EV_REL, REL_X, -5));
            buf.extend(rec(long, EV_SYN, 0, 0));
            buf.extend([1, 2, 3]); // partial record is ignored
            assert_eq!(record_size(long), if long == 4 { 16 } else { 24 });
            assert_eq!(
                parse_records(&buf, long),
                vec![RawEvent::key(28, 1), RawEvent::new(EV_REL, REL_X, -5), RawEvent::syn()]
            );
        }
    }

    fn wires(v: Vec<Out>) -> Vec<Vec<u8>> {
        v.into_iter()
            .filter_map(|o| match o {
                Out::Wire(w) => Some(w),
                Out::Quit => None,
            })
            .collect()
    }

    fn typed(m: &mut InputMapper, evs: &[RawEvent]) -> Vec<Out> {
        evs.iter().flat_map(|e| m.feed(DeviceKind::Keyboard, *e, 0.0)).collect()
    }

    fn cp(w: &[u8]) -> (u32, u8) {
        assert_eq!(w[0], 0x01);
        (u32::from_le_bytes([w[1], w[2], w[3], w[4]]), w[5])
    }

    #[test]
    fn keys_tab_enter_arrows_and_text() {
        let mut m = InputMapper::new(GEO, Keymap::Us);
        // Tab, Shift+Tab, Enter, Space, Down, 'a', Shift+'a', Shift+'1', release of 'a' sends nothing.
        let evs = [
            RawEvent::key(15, 1),
            RawEvent::key(15, 0),
            RawEvent::key(42, 1),
            RawEvent::key(15, 1),
            RawEvent::key(15, 0),
            RawEvent::key(30, 1),
            RawEvent::key(30, 0),
            RawEvent::key(2, 1),
            RawEvent::key(2, 0),
            RawEvent::key(42, 0),
            RawEvent::key(28, 1),
            RawEvent::key(57, 1),
            RawEvent::key(108, 1),
            RawEvent::key(30, 1),
            RawEvent::key(30, 2), // autorepeat counts as a press
        ];
        let w = wires(typed(&mut m, &evs));
        let got: Vec<_> = w.iter().map(|x| cp(x)).collect();
        assert_eq!(
            got,
            vec![(9, 0), (9, 1), ('A' as u32, 1), ('!' as u32, 1), (13, 0), (32, 0), (0xF701, 0), (97, 0), (97, 0)]
        );
    }

    #[test]
    fn caps_lock_and_ctrl_flags() {
        let mut m = InputMapper::new(GEO, Keymap::Us);
        let w = wires(typed(&mut m, &[RawEvent::key(58, 1), RawEvent::key(58, 0), RawEvent::key(30, 1), RawEvent::key(29, 1), RawEvent::key(48, 1)]));
        assert_eq!(cp(&w[0]), ('A' as u32, 0));
        assert_eq!(cp(&w[1]), ('B' as u32, 0b10), "caps lock still upper-cases, ctrl is a flag");
    }

    #[test]
    fn polish_altgr_letters() {
        let mut m = InputMapper::new(GEO, Keymap::Pl);
        let w = wires(typed(
            &mut m,
            &[RawEvent::key(100, 1), RawEvent::key(30, 1), RawEvent::key(44, 1), RawEvent::key(42, 1), RawEvent::key(38, 1), RawEvent::key(100, 0), RawEvent::key(44, 1)],
        ));
        let got: Vec<_> = w.iter().map(|x| char::from_u32(cp(x).0).unwrap()).collect();
        assert_eq!(got, vec!['ą', 'ż', 'Ł', 'Z']);
        let mut us = InputMapper::new(GEO, Keymap::Us);
        let w = wires(typed(&mut us, &[RawEvent::key(100, 1), RawEvent::key(30, 1)]));
        assert_eq!(cp(&w[0]).0, 'a' as u32, "AltGr letters need the pl keymap");
    }

    #[test]
    fn exit_keys() {
        let mut m = InputMapper::new(GEO, Keymap::Us);
        assert_eq!(typed(&mut m, &[RawEvent::key(KEY_ESC, 1)]), vec![Out::Quit]);
        assert!(typed(&mut m, &[RawEvent::key(KEY_Q, 1)]).iter().all(|o| matches!(o, Out::Wire(_))), "plain q is text");
        assert_eq!(typed(&mut m, &[RawEvent::key(29, 1), RawEvent::key(KEY_Q, 1)]), vec![Out::Quit]);
    }

    fn pointer(w: &[u8]) -> (f32, f32, u8, u8) {
        assert_eq!((w[0], w.len()), (0x03, 12));
        (f32::from_le_bytes([w[1], w[2], w[3], w[4]]), f32::from_le_bytes([w[5], w[6], w[7], w[8]]), w[9], w[10])
    }

    fn rel(m: &mut InputMapper, dx: i32, dy: i32, t: f64) -> Vec<Vec<u8>> {
        let mut o = vec![];
        if dx != 0 {
            o.extend(m.feed(DeviceKind::Relative, RawEvent::new(EV_REL, REL_X, dx), t));
        }
        if dy != 0 {
            o.extend(m.feed(DeviceKind::Relative, RawEvent::new(EV_REL, REL_Y, dy), t));
        }
        o.extend(m.feed(DeviceKind::Relative, RawEvent::syn(), t));
        wires(o)
    }

    #[test]
    fn relative_motion_is_clamped_and_becomes_cell_coordinates() {
        let mut m = InputMapper::new(GEO, Keymap::Us);
        // Start is the page centre: (8 + 504, 300). Throw the pointer into the corner.
        rel(&mut m, -5000, -5000, 0.0);
        assert_eq!(m.pointer(), (0, 0));
        rel(&mut m, 5000, 5000, 100.0);
        assert_eq!(m.pointer(), (1023, 599));
        // Place at px (8 + 96, 100) = cell (10.0, 5.0).
        rel(&mut m, -5000, -5000, 200.0);
        let w = rel(&mut m, 104, 100, 300.0);
        let (x, y, b, a) = pointer(&w[0]);
        assert!((x - 10.0).abs() < 1e-4 && (y - 5.0).abs() < 1e-4 && b == 5 && a == 2, "hover: {x} {y} {b} {a}");
    }

    #[test]
    fn click_press_and_release_at_the_cell() {
        let mut m = InputMapper::new(GEO, Keymap::Us);
        rel(&mut m, -5000, -5000, 0.0);
        rel(&mut m, 8 + 96 + 4, 100 + 5, 50.0); // cell (10.4166.., 5.25)
        let dn = wires(m.feed(DeviceKind::Relative, RawEvent::key(BTN_LEFT, 1), 60.0));
        let up = wires(m.feed(DeviceKind::Relative, RawEvent::key(BTN_LEFT, 0), 90.0));
        assert_eq!(dn.len(), 1);
        assert_eq!(up.len(), 1);
        let (x, y, b, a) = pointer(&dn[0]);
        assert!((x - 100.0 / 9.6).abs() < 1e-3 && (y - 105.0 / 20.0).abs() < 1e-4, "{x} {y}");
        assert_eq!((b, a), (0, 0));
        assert_eq!((pointer(&up[0]).2, pointer(&up[0]).3), (0, 1));
        // right button and wheel use the web codes
        let r = wires(m.feed(DeviceKind::Relative, RawEvent::key(BTN_RIGHT, 1), 100.0));
        assert_eq!(pointer(&r[0]).2, 2);
        m.feed(DeviceKind::Relative, RawEvent::key(BTN_RIGHT, 0), 101.0);
        let wh = wires(m.feed(DeviceKind::Relative, RawEvent::new(EV_REL, REL_WHEEL, 1), 102.0));
        assert_eq!(wh.iter().map(|x| pointer(x).2).collect::<Vec<_>>(), vec![3, 3]);
    }

    #[test]
    fn moves_are_throttled_with_a_trailing_flush_and_drag_carries_the_button() {
        let mut m = InputMapper::new(GEO, Keymap::Us);
        assert_eq!(rel(&mut m, 40, 0, 0.0).len(), 1);
        assert!(rel(&mut m, 40, 0, 5.0).is_empty(), "inside the 16 ms window");
        assert_eq!(m.next_flush_ms(5.0), Some(11.0));
        assert!(wires(m.flush(10.0)).is_empty());
        assert_eq!(wires(m.flush(16.0)).len(), 1, "trailing move is not lost");
        assert_eq!(m.next_flush_ms(16.0), None);
        m.feed(DeviceKind::Relative, RawEvent::key(BTN_LEFT, 1), 100.0);
        let d = rel(&mut m, 50, 0, 200.0);
        assert_eq!((pointer(&d[0]).2, pointer(&d[0]).3), (0, 2), "drag move with the left button");
    }

    #[test]
    fn clicks_outside_the_page_are_dropped_together_with_their_release() {
        let mut m = InputMapper::new(GEO, Keymap::Us);
        rel(&mut m, -5000, 0, 0.0); // x = 0 < origin_x 8
        assert!(wires(m.feed(DeviceKind::Relative, RawEvent::key(BTN_LEFT, 1), 10.0)).is_empty());
        assert!(wires(m.feed(DeviceKind::Relative, RawEvent::key(BTN_LEFT, 0), 20.0)).is_empty());
        // press inside, drag out, release still arrives
        rel(&mut m, 100, 0, 100.0);
        assert_eq!(wires(m.feed(DeviceKind::Relative, RawEvent::key(BTN_LEFT, 1), 110.0)).len(), 1);
        rel(&mut m, 5000, 0, 200.0);
        let up = wires(m.feed(DeviceKind::Relative, RawEvent::key(BTN_LEFT, 0), 210.0));
        assert_eq!(up.len(), 1);
        assert!(pointer(&up[0]).0 <= (1008.0 / 9.6) as f32 + 1e-3, "clamped into the page");
    }

    #[test]
    fn touchpad_acts_relative_and_lifting_the_finger_resets_the_origin() {
        let mut m = InputMapper::new(GEO, Keymap::Us);
        let kind = DeviceKind::Touchpad { x: (0, 1023), y: (0, 599) };
        let before = m.pointer();
        let feed = |m: &mut InputMapper, evs: &[RawEvent], t: f64| -> Vec<Vec<u8>> { evs.iter().flat_map(|e| wires(m.feed(kind, *e, t))).collect() };
        feed(&mut m, &[RawEvent::key(BTN_TOUCH, 1), RawEvent::new(EV_ABS, ABS_X, 100), RawEvent::new(EV_ABS, ABS_Y, 100), RawEvent::syn()], 0.0);
        assert_eq!(m.pointer(), before, "first sample of a touch only sets the origin");
        feed(&mut m, &[RawEvent::new(EV_ABS, ABS_X, 150), RawEvent::new(EV_ABS, ABS_Y, 90), RawEvent::syn()], 20.0);
        assert_eq!(m.pointer(), (before.0 + 50, before.1 - 10));
        feed(&mut m, &[RawEvent::key(BTN_TOUCH, 0), RawEvent::syn()], 30.0);
        feed(&mut m, &[RawEvent::key(BTN_TOUCH, 1), RawEvent::new(EV_ABS, ABS_X, 900), RawEvent::new(EV_ABS, ABS_Y, 500), RawEvent::syn()], 40.0);
        assert_eq!(m.pointer(), (before.0 + 50, before.1 - 10), "a new touch does not jump");
        let dn = feed(&mut m, &[RawEvent::key(BTN_LEFT, 1)], 50.0);
        assert_eq!(dn.len(), 1, "the pad button clicks");
    }

    #[test]
    fn touchscreen_tap_uses_the_absolute_range() {
        let mut m = InputMapper::new(GEO, Keymap::Us);
        let kind = DeviceKind::Absolute { x: (0, 4095), y: (0, 4095) };
        let mut w = vec![];
        for e in [
            RawEvent::new(EV_ABS, ABS_X, 2048),
            RawEvent::new(EV_ABS, ABS_Y, 2048),
            RawEvent::key(BTN_TOUCH, 1),
            RawEvent::syn(),
            RawEvent::key(BTN_TOUCH, 0),
            RawEvent::syn(),
        ] {
            w.extend(wires(m.feed(kind, e, 1000.0)));
        }
        let acts: Vec<_> = w.iter().map(|x| (pointer(x).2, pointer(x).3)).collect();
        assert_eq!(acts, vec![(5, 2), (0, 0), (0, 1)], "hover to the spot, press, release");
        let (x, y, ..) = pointer(&w[1]);
        assert!((x - (511.5 - 8.0) / 9.6).abs() < 0.2 && (y - 299.5 / 20.0).abs() < 0.2, "{x} {y}");
    }

    // ---- BAD ACTOR 7.2b regressions ----

    #[test]
    fn ba_keys_held_before_start_do_not_repeat_into_the_page() {
        // The Enter that launched `oxide` is still down when the grab starts: its autorepeat
        // (value 2) and release must not activate anything.
        let mut m = InputMapper::new(GEO, Keymap::Us);
        assert!(typed(&mut m, &[RawEvent::key(28, 2), RawEvent::key(28, 2), RawEvent::key(28, 0)]).is_empty());
        // A shift released that we never saw pressed leaves shift off.
        assert!(typed(&mut m, &[RawEvent::key(42, 0)]).is_empty());
        let w = wires(typed(&mut m, &[RawEvent::key(30, 1)]));
        assert_eq!(cp(&w[0]), ('a' as u32, 0));
        // After a real press, autorepeat works.
        let w = wires(typed(&mut m, &[RawEvent::key(28, 1), RawEvent::key(28, 2), RawEvent::key(28, 0)]));
        assert_eq!(w.len(), 2);
    }

    #[test]
    fn ba_out_of_range_key_codes_and_values_are_ignored() {
        let mut m = InputMapper::new(GEO, Keymap::Pl);
        for code in [0x300u16, 0x2ff, 0x1000, u16::MAX] {
            for v in [1, 2, 0, -1, i32::MIN, i32::MAX] {
                let _ = typed(&mut m, &[RawEvent::key(code, v)]);
            }
        }
        // Still sane afterwards.
        let w = wires(typed(&mut m, &[RawEvent::key(30, 1)]));
        assert_eq!(cp(&w[0]).0, 'a' as u32);
    }

    #[test]
    fn ba_caps_lock_upper_cases_polish_letters_too() {
        let mut m = InputMapper::new(GEO, Keymap::Pl);
        let w = wires(typed(
            &mut m,
            &[RawEvent::key(58, 1), RawEvent::key(58, 0), RawEvent::key(100, 1), RawEvent::key(30, 1), RawEvent::key(30, 0), RawEvent::key(42, 1), RawEvent::key(30, 1)],
        ));
        let got: Vec<_> = w.iter().map(|x| char::from_u32(cp(x).0).unwrap()).collect();
        assert_eq!(got, vec!['Ą', 'ą'], "caps: upper; caps + shift: lower");
    }

    #[test]
    fn ba_touchpad_extreme_samples_do_not_wrap() {
        // last = i32::MAX, next = i32::MIN: a huge move left (clamped to 0), never a wrapped +1.
        let mut m = InputMapper::new(GEO, Keymap::Us);
        let kind = DeviceKind::Touchpad { x: (0, 1023), y: (0, 599) };
        for e in [RawEvent::new(EV_ABS, ABS_X, i32::MAX), RawEvent::new(EV_ABS, ABS_X, i32::MIN), RawEvent::syn()] {
            m.feed(kind, e, 0.0);
        }
        assert_eq!(m.pointer().0, 0);
        for e in [RawEvent::new(EV_ABS, ABS_Y, i32::MIN), RawEvent::new(EV_ABS, ABS_Y, i32::MAX), RawEvent::syn()] {
            m.feed(kind, e, 50.0);
        }
        assert_eq!(m.pointer().1, 599);
    }

    /// A tiny deterministic generator (no dev-dependency needed).
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 16
        }
        fn pick(&mut self, v: &[i32]) -> i32 {
            v[(self.next() % v.len() as u64) as usize]
        }
    }

    #[test]
    fn ba_random_record_streams_keep_the_pointer_on_screen_and_messages_well_formed() {
        let edge = [i32::MIN, i32::MIN + 1, -1, 0, 1, 2, 599, 1023, 4095, i32::MAX - 1, i32::MAX];
        let ranges = [(0, 0), (5, 5), (-100, -200), (i32::MIN, i32::MAX), (-4096, 4095), (0, 1)];
        let mut g = Lcg(7);
        for round in 0..400u64 {
            let geo = Geometry {
                screen_w: [1u32, 2, 13, 1024][(round % 4) as usize],
                screen_h: [1u32, 3, 600][(round % 3) as usize],
                origin_x: 0,
                origin_y: 0,
                page_w: 1,
                page_h: 1,
                cell_w: 9.6,
                cell_h: 20.0,
            };
            let geo = Geometry { page_w: geo.screen_w, page_h: geo.screen_h, ..geo };
            let mut m = InputMapper::new(geo, if round % 2 == 0 { Keymap::Us } else { Keymap::Pl });
            let r = |g: &mut Lcg| ranges[(g.next() % ranges.len() as u64) as usize];
            let kinds = [
                DeviceKind::Keyboard,
                DeviceKind::Relative,
                DeviceKind::Absolute { x: r(&mut g), y: r(&mut g) },
                DeviceKind::Touchpad { x: r(&mut g), y: r(&mut g) },
            ];
            let mut t = 0.0;
            for _ in 0..300 {
                let kind = kinds[(g.next() % 4) as usize];
                let ty = [EV_SYN, EV_KEY, EV_REL, EV_ABS, 4, 0x1f][(g.next() % 6) as usize];
                let code = if g.next() % 3 == 0 { (g.next() & 0xffff) as u16 } else { (g.next() % 12) as u16 + [0u16, 0x110, 0x14a, 28, 100][(g.next() % 5) as usize] };
                let value = if g.next() % 2 == 0 { g.pick(&edge) } else { (g.next() as i32) % 3 };
                t += (g.next() % 40) as f64;
                for o in m.feed(kind, RawEvent::new(ty, code, value), t).into_iter().chain(m.flush(t)) {
                    if let Out::Wire(w) = o {
                        match w[0] {
                            0x01 => assert_eq!(w.len(), 6),
                            0x03 => {
                                let (x, y, b, a) = pointer(&w);
                                assert!(x.is_finite() && y.is_finite() && x >= 0.0 && y >= 0.0, "{x} {y}");
                                assert!(b <= 5 && a <= 2);
                            }
                            other => panic!("unexpected message {other:#x}"),
                        }
                    }
                }
                let (px, py) = m.pointer();
                assert!(px >= 0 && py >= 0 && (px as u32) < geo.screen_w && (py as u32) < geo.screen_h, "pointer {px},{py} off a {}x{} screen", geo.screen_w, geo.screen_h);
            }
        }
    }

    #[test]
    fn ba_random_byte_buffers_parse_without_panicking() {
        let mut g = Lcg(11);
        for len in 0..200usize {
            let buf: Vec<u8> = (0..len).map(|_| g.next() as u8).collect();
            for long in [4usize, 8] {
                assert_eq!(parse_records(&buf, long).len(), len / record_size(long));
            }
        }
    }
}
