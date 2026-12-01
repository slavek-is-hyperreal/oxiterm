//! Native input to wire messages (Stage 5.4). Window-system independent: the winit glue extracts
//! primitives and calls these, so the whole mapping is testable without a display.
//!
//! Coordinates: every pointer position is in **physical pixels** of the window (what winit's
//! `CursorMoved` reports), divided once by the cell size in physical pixels
//! ([`oxiterm_gpu::cell_px_for_scale`] at the window's `scale_factor`). That is the same
//! reference-cell unit the layout and the display list use, exactly as the browser client does
//! (`x = (clientX - canvasLeft) / cellW`). Dividing by the scale factor a second time would shift
//! every click, so there is no other place where it is applied.

use crate::proto::{
    self, ACT_MOVE, ACT_PRESS, ACT_RELEASE, BTN_LEFT, BTN_MIDDLE, BTN_NONE, BTN_RIGHT, BTN_WHEEL_DOWN,
    BTN_WHEEL_UP, MOD_ALT, MOD_CTRL, MOD_SHIFT,
};

/// Same throttles as the browser client.
pub const MOVE_THROTTLE_MS: u64 = 16;
pub const WHEEL_THROTTLE_MS: u64 = 50;
const MOVE_STEP_CELLS: f32 = 0.05;

/// Modifier state as wire flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Mods {
    pub fn flags(self) -> u8 {
        (if self.shift { MOD_SHIFT } else { 0 })
            | (if self.ctrl { MOD_CTRL } else { 0 })
            | (if self.alt { MOD_ALT } else { 0 })
    }
}

/// Pointer buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
    Other,
}

impl Button {
    fn wire(self) -> Option<u8> {
        match self {
            Self::Left => Some(BTN_LEFT),
            Self::Middle => Some(BTN_MIDDLE),
            Self::Right => Some(BTN_RIGHT),
            Self::Other => None,
        }
    }
}

/// Keys the server understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Tab,
    Enter,
    Backspace,
    Escape,
    Delete,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
}

impl Key {
    /// Wire code point and whether the modifiers travel with it (arrows are sent without, like the
    /// browser client).
    fn wire(self) -> (u32, bool) {
        match self {
            Self::Char(c) => (u32::from(c), true),
            Self::Tab => (9, true),
            Self::Enter => (13, true),
            Self::Backspace => (8, true),
            Self::Escape => (27, true),
            Self::Delete => (127, true),
            Self::Up => (0xF700, false),
            Self::Down => (0xF701, false),
            Self::Right => (0xF702, false),
            Self::Left => (0xF703, false),
            Self::PageUp => (0xF72E, false),
            Self::PageDown => (0xF72D, false),
            Self::Home => (0xF729, false),
            Self::End => (0xF72B, false),
        }
    }
}

/// Pointer and key state of one connection.
#[derive(Debug, Clone)]
pub struct InputMapper {
    cell_w: f64,
    cell_h: f64,
    /// Last known cursor position (physical px), `None` while the cursor is outside the window.
    cursor: Option<(f64, f64)>,
    /// Last position the cursor had inside the window; a release outside is sent there.
    last_cursor: Option<(f64, f64)>,
    pressed: Option<u8>,
    last_sent: Option<(f32, f32)>,
    last_move_ms: u64,
    last_wheel_ms: u64,
}

impl InputMapper {
    pub fn new(cell_w: f64, cell_h: f64) -> Self {
        Self {
            cell_w,
            cell_h,
            cursor: None,
            last_cursor: None,
            pressed: None,
            last_sent: None,
            last_move_ms: 0,
            last_wheel_ms: 0,
        }
    }

    /// New cell size in physical pixels (the window scale changed). The remembered cursor position
    /// is physical pixels and stays valid.
    pub fn set_cell_px(&mut self, cell_w: f64, cell_h: f64) {
        self.cell_w = cell_w;
        self.cell_h = cell_h;
        self.last_sent = None;
    }

    pub fn cell_px(&self) -> (f64, f64) {
        (self.cell_w, self.cell_h)
    }

    /// Physical pixels to 0-based reference cells.
    pub fn to_cells(&self, px: f64, py: f64) -> (f32, f32) {
        ((px / self.cell_w) as f32, (py / self.cell_h) as f32)
    }

    fn pointer(&self, px: f64, py: f64, button: u8, action: u8, mods: Mods) -> Vec<u8> {
        let (x, y) = self.to_cells(px, py);
        proto::pointer(x, y, button, action, mods.flags())
    }

    /// `CursorMoved`. A drag sends `move` with the pressed button, otherwise it is a hover (button
    /// 5), both throttled and step-limited like the browser.
    pub fn cursor_moved(&mut self, px: f64, py: f64, mods: Mods, now_ms: u64) -> Vec<Vec<u8>> {
        self.cursor = Some((px, py));
        self.last_cursor = Some((px, py));
        let (x, y) = self.to_cells(px, py);
        let moved = self.last_sent.is_none_or(|(lx, ly)| {
            (x - lx).abs() >= MOVE_STEP_CELLS || (y - ly).abs() >= MOVE_STEP_CELLS
        });
        if !moved || now_ms.saturating_sub(self.last_move_ms) < MOVE_THROTTLE_MS {
            return Vec::new();
        }
        self.last_sent = Some((x, y));
        self.last_move_ms = now_ms;
        let button = self.pressed.unwrap_or(BTN_NONE);
        vec![self.pointer(px, py, button, ACT_MOVE, mods)]
    }

    /// The window lost focus (alt-tab mid-drag): releases a held button at the last known position
    /// and forgets the pressed state.
    pub fn focus_lost(&mut self) -> Vec<Vec<u8>> {
        let Some(b) = self.pressed.take() else { return Vec::new() };
        let (px, py) = self.cursor.unwrap_or((-1.0, -1.0));
        let (x, y) = if self.cursor.is_some() { self.to_cells(px, py) } else { (-1.0, -1.0) };
        self.last_sent = None;
        vec![proto::pointer(x, y, b, ACT_RELEASE, 0)]
    }

    /// `CursorLeft`: hover leaves (`-1, -1`), unless a drag is in progress.
    pub fn cursor_left(&mut self) -> Vec<Vec<u8>> {
        self.cursor = None;
        self.last_sent = None;
        if self.pressed.is_some() {
            return Vec::new();
        }
        vec![proto::pointer(-1.0, -1.0, BTN_NONE, ACT_MOVE, 0)]
    }

    /// `MouseInput`. A press/release is always sent at the exact current cursor position (a move
    /// that the throttle swallowed must not leave the click at a stale point).
    pub fn button(&mut self, button: Button, pressed: bool, mods: Mods) -> Vec<Vec<u8>> {
        // Back/forward and other extra buttons have no wire code (5 means "no button").
        let Some(b) = button.wire() else { return Vec::new() };
        if !pressed && self.pressed.is_none() {
            return Vec::new(); // a release of a press that never reached us
        }
        let Some((px, py)) = self.cursor.or(if pressed { None } else { self.last_cursor }) else {
            return Vec::new();
        };
        let action = if pressed {
            self.pressed = Some(b);
            ACT_PRESS
        } else {
            self.pressed = None;
            ACT_RELEASE
        };
        let (x, y) = self.to_cells(px, py);
        self.last_sent = Some((x, y));
        vec![self.pointer(px, py, b, action, mods)]
    }

    /// `MouseWheel`. `up` is true for content moving down / scroll up (winit `y > 0`); the browser's
    /// `deltaY > 0` means the opposite, so the sign is flipped relative to `index.html`.
    pub fn wheel(&mut self, delta_y: f64, mods: Mods, now_ms: u64) -> Vec<Vec<u8>> {
        let Some((px, py)) = self.cursor else { return Vec::new() };
        if delta_y == 0.0 || now_ms.saturating_sub(self.last_wheel_ms) < WHEEL_THROTTLE_MS {
            return Vec::new();
        }
        self.last_wheel_ms = now_ms;
        let b = if delta_y > 0.0 { BTN_WHEEL_UP } else { BTN_WHEEL_DOWN };
        vec![self.pointer(px, py, b, ACT_PRESS, mods)]
    }

    /// A key press (never a release).
    pub fn key(key: Key, mods: Mods) -> Vec<u8> {
        let (cp, with_mods) = key.wire();
        proto::key(cp, if with_mods { mods.flags() } else { 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(m: &[u8]) -> (f32, f32, u8, u8, u8) {
        assert_eq!(m[0], 0x03);
        let x = f32::from_le_bytes(m[1..5].try_into().unwrap());
        let y = f32::from_le_bytes(m[5..9].try_into().unwrap());
        (x, y, m[9], m[10], m[11])
    }

    #[test]
    fn click_maps_physical_px_to_cells_once() {
        for scale in [1.0, 1.5] {
            let (cw, ch) = oxiterm_gpu::cell_px_for_scale(scale);
            let mut m = InputMapper::new(cw, ch);
            // centre of cell (10, 5) in physical pixels
            let (px, py) = ((10.5 * cw), (5.5 * ch));
            m.cursor_moved(px, py, Mods::default(), 100);
            let press = m.button(Button::Left, true, Mods::default());
            let (x, y, b, a, _) = decode(&press[0]);
            assert!((x - 10.5).abs() < 1e-4 && (y - 5.5).abs() < 1e-4, "scale {scale}: {x},{y}");
            assert_eq!((b, a), (0, 0));
            let rel = m.button(Button::Left, false, Mods::default());
            assert_eq!(decode(&rel[0]).3, 1);
        }
    }

    #[test]
    fn hover_leave_wheel_and_throttles() {
        let mut m = InputMapper::new(9.6, 20.0);
        let first = m.cursor_moved(96.0, 40.0, Mods::default(), 100);
        assert_eq!(decode(&first[0]).2, 5);
        assert_eq!(decode(&first[0]).3, 2);
        // inside 16 ms: dropped; a sub-step move: dropped
        assert!(m.cursor_moved(120.0, 40.0, Mods::default(), 105).is_empty());
        assert!(m.cursor_moved(96.1, 40.0, Mods::default(), 200).is_empty());
        assert_eq!(m.cursor_moved(150.0, 40.0, Mods::default(), 200).len(), 1);
        let leave = m.cursor_left();
        assert_eq!(decode(&leave[0]), (-1.0, -1.0, 5, 2, 0));
        // wheel: winit y > 0 = up = button 3; 50 ms throttle
        m.cursor_moved(96.0, 40.0, Mods::default(), 300);
        assert_eq!(decode(&m.wheel(1.0, Mods::default(), 400)[0]).2, 3);
        assert!(m.wheel(-1.0, Mods::default(), 420).is_empty());
        assert_eq!(decode(&m.wheel(-1.0, Mods::default(), 460)[0]).2, 4);
    }

    #[test]
    fn keys_like_the_browser() {
        let none = Mods::default();
        let shift = Mods { shift: true, ..Mods::default() };
        assert_eq!(InputMapper::key(Key::Tab, none), [0x01, 9, 0, 0, 0, 0]);
        assert_eq!(InputMapper::key(Key::Tab, shift), [0x01, 9, 0, 0, 0, 1]);
        assert_eq!(InputMapper::key(Key::Down, shift), [0x01, 0x01, 0xF7, 0, 0, 0]);
        assert_eq!(InputMapper::key(Key::Char('a'), Mods { ctrl: true, ..none }), [0x01, 97, 0, 0, 0, 2]);
        assert_eq!(InputMapper::key(Key::Enter, none)[1], 13);
        assert_eq!(InputMapper::key(Key::Backspace, none)[1], 8);
        assert_eq!(InputMapper::key(Key::Escape, none)[1], 27);
        assert_eq!(InputMapper::key(Key::Delete, none)[1], 127);
    }

    #[test]
    fn drag_sends_moves_with_the_pressed_button() {
        let mut m = InputMapper::new(9.6, 20.0);
        m.cursor_moved(10.0, 10.0, Mods::default(), 100);
        m.button(Button::Left, true, Mods::default());
        let mv = m.cursor_moved(80.0, 10.0, Mods::default(), 200);
        let (_, _, b, a, _) = decode(&mv[0]);
        assert_eq!((b, a), (0, 2));
        // leaving the window mid-drag sends nothing
        assert!(m.cursor_left().is_empty());
    }

    #[test]
    fn release_outside_focus_loss_and_extra_buttons() {
        let mut m = InputMapper::new(9.6, 20.0);
        m.cursor_moved(50.0, 50.0, Mods::default(), 100);
        m.button(Button::Left, true, Mods::default());
        // back/forward neither send nor clear the held button
        assert!(m.button(Button::Other, true, Mods::default()).is_empty());
        assert!(m.button(Button::Other, false, Mods::default()).is_empty());
        m.cursor_left();
        let rel = m.button(Button::Left, false, Mods::default());
        assert_eq!((decode(&rel[0]).2, decode(&rel[0]).3), (0, 1));
        // a stray release sends nothing
        assert!(m.button(Button::Left, false, Mods::default()).is_empty());
        // focus loss mid-drag releases
        m.cursor_moved(60.0, 50.0, Mods::default(), 300);
        m.button(Button::Right, true, Mods::default());
        let f = m.focus_lost();
        assert_eq!((decode(&f[0]).2, decode(&f[0]).3), (2, 1));
        assert!(m.focus_lost().is_empty());
        assert_eq!(decode(&m.cursor_moved(200.0, 90.0, Mods::default(), 500)[0]).2, 5);
    }
}
