//! Scripted input for the OxiDE runner: tests and unattended runs on hardware where nobody can
//! click (`oxide run page.thtml --script steps.txt`). A script produces RAW evdev records that go
//! through the same [`InputMapper`](crate::evdev::InputMapper) as a real device, so the mapping is
//! exercised too.
//!
//! One command per line, `#` starts a comment:
//!
//! ```text
//! key tab              key shift+tab     key enter     key ctrl+q     key a     (names: tab enter space esc
//!                      backspace delete up down left right home end pageup pagedown, or one character)
//! type hello World     text as key presses (US layout characters)
//! move X Y             pointer to screen pixel X Y (absolute device)
//! rel DX DY            relative motion
//! click X Y            move + left press + release at screen pixel X Y
//! clickon TEXT         click the centre of the text TEXT on the page
//! wait MS              let time pass (timers fire)
//! snapshot FILE.png    write the screen as PNG
//! quit
//! ```
//! The script ends with an implicit `quit`.

use std::collections::VecDeque;
use std::path::PathBuf;

use crate::evdev::{DeviceKind, RawEvent, ABS_X, ABS_Y, BTN_LEFT, EV_ABS, EV_REL, REL_X, REL_Y};
use crate::runner::{EventFeed, FeedEvent, WallClock};

/// The synthetic absolute pointer of scripts: raw range = screen pixels.
pub fn virtual_touch(sw: u32, sh: u32) -> DeviceKind {
    DeviceKind::Absolute { x: (0, sw.saturating_sub(1) as i32), y: (0, sh.saturating_sub(1) as i32) }
}

/// Raw records of a left click at screen pixel (`x`, `y`) on [`virtual_touch`].
pub fn click_events(x: u32, y: u32, _sw: u32, _sh: u32) -> Vec<RawEvent> {
    vec![
        RawEvent::new(EV_ABS, ABS_X, x as i32),
        RawEvent::new(EV_ABS, ABS_Y, y as i32),
        RawEvent::syn(),
        RawEvent::key(BTN_LEFT, 1),
        RawEvent::syn(),
        RawEvent::key(BTN_LEFT, 0),
        RawEvent::syn(),
    ]
}

#[derive(Debug, Clone, PartialEq)]
enum Cmd {
    Events(DeviceKind, Vec<RawEvent>),
    ClickOn(String),
    Wait(f64),
    Snapshot(PathBuf),
    Quit,
}

fn key_code(name: &str) -> Option<(u16, bool)> {
    let c = match name {
        "esc" => 1,
        "backspace" => 14,
        "tab" => 15,
        "enter" => 28,
        "space" => 57,
        "delete" => 111,
        "up" => 103,
        "down" => 108,
        "left" => 105,
        "right" => 106,
        "home" => 102,
        "end" => 107,
        "pageup" => 104,
        "pagedown" => 109,
        _ => {
            let mut it = name.chars();
            let (ch, None) = (it.next()?, it.next()) else { return None };
            return char_code(ch);
        }
    };
    Some((c, false))
}

/// Key code and shift state that types `ch` on a US keyboard.
fn char_code(ch: char) -> Option<(u16, bool)> {
    if ch == ' ' {
        return Some((57, false));
    }
    // Reverse of the mapper's US table, found by feeding it.
    for code in 2u16..=53 {
        for shift in [false, true] {
            let mut m = crate::evdev::InputMapper::new(
                crate::evdev::Geometry { screen_w: 1, screen_h: 1, origin_x: 0, origin_y: 0, page_w: 1, page_h: 1, cell_w: 1.0, cell_h: 1.0 },
                crate::evdev::Keymap::Us,
            );
            let mut evs = vec![];
            if shift {
                evs.extend(m.feed(DeviceKind::Keyboard, RawEvent::key(42, 1), 0.0));
            }
            evs.extend(m.feed(DeviceKind::Keyboard, RawEvent::key(code, 1), 0.0));
            if let Some(crate::evdev::Out::Wire(w)) = evs.last() {
                if w.len() == 6 && u32::from_le_bytes([w[1], w[2], w[3], w[4]]) == ch as u32 {
                    return Some((code, shift));
                }
            }
        }
    }
    None
}

fn key_events(code: u16, shift: bool, ctrl: bool, alt: bool) -> Vec<RawEvent> {
    let mut v = vec![];
    let mods: Vec<u16> = [(shift, 42u16), (ctrl, 29), (alt, 56)].iter().filter(|m| m.0).map(|m| m.1).collect();
    v.extend(mods.iter().map(|&m| RawEvent::key(m, 1)));
    v.push(RawEvent::key(code, 1));
    v.push(RawEvent::key(code, 0));
    v.extend(mods.iter().rev().map(|&m| RawEvent::key(m, 0)));
    v
}

fn parse(text: &str, sw: u32, sh: u32) -> Result<VecDeque<Cmd>, String> {
    let mut out = VecDeque::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let err = |m: &str| format!("script line {}: {m}", n + 1);
        let (cmd, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(a, b)| (a, b.trim()));
        let two = |rest: &str| -> Result<(i32, i32), String> {
            let mut it = rest.split_whitespace().map(str::parse::<i32>);
            match (it.next(), it.next(), it.next()) {
                (Some(Ok(a)), Some(Ok(b)), None) => Ok((a, b)),
                _ => Err(err("expected two integers")),
            }
        };
        match cmd {
            "key" => {
                let (mut shift, mut ctrl, mut alt) = (false, false, false);
                // `key +` and `key ctrl++` name the plus key itself.
                let (mods, name) = match rest.strip_suffix('+') {
                    Some(m) if m.is_empty() || m.ends_with('+') => (m.strip_suffix('+').unwrap_or(m), "+"),
                    _ => rest.rsplit_once('+').map_or(("", rest), |(m, n)| (m, n)),
                };
                let parts: Vec<&str> = if mods.is_empty() { vec![] } else { mods.split('+').collect() };
                for p in parts {
                    match p {
                        "shift" => shift = true,
                        "ctrl" => ctrl = true,
                        "alt" => alt = true,
                        _ => return Err(err(&format!("unknown modifier {p:?}"))),
                    }
                }
                let (code, s) = key_code(name).ok_or_else(|| err(&format!("unknown key {name:?}")))?;
                out.push_back(Cmd::Events(DeviceKind::Keyboard, key_events(code, shift || s, ctrl, alt)));
            }
            "type" => {
                let mut evs = vec![];
                for ch in rest.chars() {
                    let (c, s) = char_code(ch).ok_or_else(|| err(&format!("cannot type {ch:?}")))?;
                    evs.extend(key_events(c, s, false, false));
                }
                out.push_back(Cmd::Events(DeviceKind::Keyboard, evs));
            }
            "move" => {
                let (x, y) = two(rest)?;
                out.push_back(Cmd::Events(
                    virtual_touch(sw, sh),
                    vec![RawEvent::new(EV_ABS, ABS_X, x), RawEvent::new(EV_ABS, ABS_Y, y), RawEvent::syn()],
                ));
            }
            "rel" => {
                let (x, y) = two(rest)?;
                out.push_back(Cmd::Events(
                    DeviceKind::Relative,
                    vec![RawEvent::new(EV_REL, REL_X, x), RawEvent::new(EV_REL, REL_Y, y), RawEvent::syn()],
                ));
            }
            "click" => {
                let (x, y) = two(rest)?;
                out.push_back(Cmd::Events(virtual_touch(sw, sh), click_events(x.max(0) as u32, y.max(0) as u32, sw, sh)));
            }
            "clickon" if !rest.is_empty() => out.push_back(Cmd::ClickOn(rest.to_string())),
            "wait" => out.push_back(Cmd::Wait(rest.parse::<f64>().map_err(|_| err("wait needs milliseconds"))?.clamp(0.0, 3_600_000.0))),
            "snapshot" if !rest.is_empty() => out.push_back(Cmd::Snapshot(PathBuf::from(rest))),
            "quit" => out.push_back(Cmd::Quit),
            _ => return Err(err(&format!("unknown command {cmd:?}"))),
        }
    }
    Ok(out)
}

/// A script as an [`EventFeed`]. Virtual time (tests: instant) or real time (hardware runs).
pub struct ScriptFeed {
    cmds: VecDeque<Cmd>,
    remaining_wait: f64,
    virtual_now: Option<f64>,
    clock: WallClock,
}

impl ScriptFeed {
    /// `realtime`: `wait` really sleeps and the clock is the wall clock; otherwise time is virtual.
    pub fn new(text: &str, screen: (u32, u32), realtime: bool) -> Result<Self, String> {
        Ok(Self {
            cmds: parse(text, screen.0, screen.1)?,
            remaining_wait: 0.0,
            virtual_now: (!realtime).then_some(1000.0),
            clock: WallClock::new(),
        })
    }
}

impl EventFeed for ScriptFeed {
    fn now_ms(&mut self) -> f64 {
        self.virtual_now.unwrap_or_else(|| self.clock.now_ms())
    }

    fn wait(&mut self, timeout_ms: Option<f64>) -> Result<Vec<FeedEvent>, String> {
        if self.remaining_wait > 0.0 {
            // Let the core's timers fire inside a long wait.
            let step = timeout_ms.map_or(self.remaining_wait, |t| t.clamp(0.0, self.remaining_wait)).max(0.001);
            let step = step.min(self.remaining_wait);
            let step = if self.virtual_now.is_none() { step.min(100.0) } else { step };
            self.remaining_wait -= step;
            match &mut self.virtual_now {
                Some(t) => *t += step,
                // Short slices: a signal or `--max-secs` is noticed within 100 ms.
                None => std::thread::sleep(std::time::Duration::from_secs_f64(step.min(100.0) / 1e3)),
            }
            return Ok(vec![]);
        }
        Ok(match self.cmds.pop_front() {
            None | Some(Cmd::Quit) => vec![FeedEvent::Quit],
            Some(Cmd::Events(k, evs)) => evs.into_iter().map(|e| FeedEvent::Input(k, e)).collect(),
            Some(Cmd::ClickOn(t)) => vec![FeedEvent::ClickOn(t)],
            Some(Cmd::Snapshot(p)) => vec![FeedEvent::Snapshot(p)],
            Some(Cmd::Wait(ms)) => {
                self.remaining_wait = ms;
                vec![]
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_keys_text_and_pointer_commands() {
        let c = parse("key shift+tab\ntype Hi!\nclick 10 20 # c\nwait 5\nquit\n", 100, 100).unwrap();
        assert_eq!(c.len(), 5);
        assert!(parse("key nope", 1, 1).is_err());
        assert!(parse("frob", 1, 1).is_err());
        assert_eq!(key_code("a"), Some((30, false)));
        assert_eq!(key_code("A"), Some((30, true)));
        assert_eq!(key_code("1"), Some((2, false)));
        assert_eq!(key_code("!"), Some((2, true)));
        // BAD ACTOR 7.2b: the plus key, alone and with a modifier.
        for k in ["key +", "key ctrl++", "key shift+a"] {
            assert!(parse(k, 1, 1).is_ok(), "{k}");
        }
        for k in ["key ctrl+", "key ctrl+++", "key meta+a"] {
            assert!(parse(k, 1, 1).is_err(), "{k}");
        }
    }
}
