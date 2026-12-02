//! The pixel buffer of a page's `<canvas>` (OxiScript `host:canvas@1`, stage 8.Draw), per session.
//!
//! The page script's canvas is rasterised by `oxiscript-canvas` (integer only, the same pixels on
//! every host). The session's script controller publishes each changed frame here under the session's
//! scope (`TerminalProfile::playback_scope`); the renderer reads it when it paints the `<canvas>`
//! node. Scoped like `PlaybackRegistry`: one visitor never sees another's canvas.
//!
//! Terminal and browser cell output use the documented integer box-filter downsample
//! (`oxiscript_canvas::downsample_rgba`) to `cols x 2*rows` pixels and print half blocks (U+2580);
//! archaic levels A3-A5 downsample to `cols x rows` and print a luminance character. Until the stream
//! protocol (U.Stream, O-26) carries pixels to a browser canvas, browsers get the same cells.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// One published frame: `w x h` RGBA8.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanvasFrame {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// Frames by scope (session id).
pub struct CanvasFrames {
    frames: Mutex<HashMap<u64, Arc<CanvasFrame>>>,
}

impl CanvasFrames {
    /// Scopes kept at once; at the cap the other scopes are dropped (they repaint on their next frame).
    const MAX_SCOPES: usize = 1024;

    pub fn get() -> &'static CanvasFrames {
        static INSTANCE: OnceLock<CanvasFrames> = OnceLock::new();
        INSTANCE.get_or_init(|| CanvasFrames { frames: Mutex::new(HashMap::new()) })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Arc<CanvasFrame>>> {
        self.frames.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Publishes the current canvas of `scope`. A frame whose buffer does not match its size is refused.
    pub fn set(&self, scope: u64, frame: CanvasFrame) -> bool {
        if frame.rgba.len() as u64 != u64::from(frame.w) * u64::from(frame.h) * 4 {
            return false;
        }
        let mut m = self.lock();
        if m.len() >= Self::MAX_SCOPES && !m.contains_key(&scope) {
            m.clear();
        }
        m.insert(scope, Arc::new(frame));
        true
    }

    pub fn frame(&self, scope: u64) -> Option<Arc<CanvasFrame>> {
        self.lock().get(&scope).cloned()
    }

    /// Forgets the canvas of a scope (its session ended or the page has no canvas any more).
    pub fn drop_scope(&self, scope: u64) {
        self.lock().remove(&scope);
    }
}

/// The `cols x rows` half-block (or, `ascii`, one-pixel-per-cell) pixels of the scope's canvas;
/// black when nothing was published. `None` when the output would be unreasonably large.
pub fn cell_pixels(scope: u64, cols: u32, rows: u32, ascii: bool) -> Option<(u32, u32, Vec<[u8; 3]>)> {
    let (tw, th) = (cols, if ascii { rows } else { rows.saturating_mul(2) });
    if u64::from(tw) * u64::from(th) > 2_000_000 {
        return None;
    }
    let px = match CanvasFrames::get().frame(scope) {
        Some(f) => oxiscript_canvas::downsample_rgba(&f.rgba, f.w, f.h, tw, th),
        None => vec![[0, 0, 0]; (tw as usize) * (th as usize)],
    };
    Some((tw, th, px))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_scoped_and_checked() {
        let f = CanvasFrames::get();
        assert!(!f.set(9_001, CanvasFrame { w: 2, h: 2, rgba: vec![0; 3] }), "wrong buffer size");
        assert!(f.set(9_001, CanvasFrame { w: 1, h: 1, rgba: vec![1, 2, 3, 255] }));
        assert!(f.frame(9_002).is_none());
        assert_eq!(f.frame(9_001).unwrap().rgba, vec![1, 2, 3, 255]);
        f.drop_scope(9_001);
        assert!(f.frame(9_001).is_none());
    }

    #[test]
    fn cell_pixels_downsample_and_default_black() {
        let (_, _, black) = cell_pixels(9_003, 4, 2, false).unwrap();
        assert_eq!(black.len(), 4 * 4);
        assert!(black.iter().all(|p| *p == [0, 0, 0]));
        CanvasFrames::get().set(9_003, CanvasFrame { w: 2, h: 2, rgba: vec![255; 16] });
        let (w, h, px) = cell_pixels(9_003, 1, 1, false).unwrap();
        assert_eq!((w, h), (1, 2));
        assert_eq!(px, vec![[255, 255, 255]; 2]);
        assert!(cell_pixels(1, 60_000, 60_000, false).is_none());
        CanvasFrames::get().drop_scope(9_003);
    }
}
