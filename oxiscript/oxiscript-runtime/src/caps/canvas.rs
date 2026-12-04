//! `host:canvas@1` (stage 8.Draw): immediate-mode 2D drawing on a surface the embedder owns.
//!
//! The embedder creates a [`CanvasHandle`] (the pixel surface plus the frame clock), registers a
//! [`CanvasProvider`] built on it, and after each guest entry reads the pixels from the handle.
//! Everything the guest does is a call into [`oxiscript_canvas::Surface`]: integer rasteriser,
//! budgets, deterministic. A guest never sees the buffer and never gets an error: an over-budget or
//! NaN call is dropped and counted (`dropped()`).
//!
//! Frames: the guest registers `on_frame(cb)`; the embedder asks for frames with
//! [`CanvasHandle::request_frame`] and calls `Runtime::pump`. The callback argument is the frame
//! counter (0, 1, 2, ...), the only clock a deterministic program should use. Every guest entry
//! (`main`, each callback) starts a new frame budget (`begin_turn`) and the drawing cost is charged
//! as fuel (`take_fuel_cost`).

use crate::capability::{CallbackEvent, Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use oxiscript_abi::idl::{self, IdlFn, Interface};
use oxiscript_canvas::{Canvas, SizeError, Stats, Surface};
use std::sync::{Arc, Mutex, MutexGuard};

/// Frames the embedder may have queued at once.
pub const MAX_PENDING_FRAMES: u32 = 8;

/// Replaced frame callbacks waiting to be released (see `on_frame`).
pub const MAX_PENDING_RELEASES: usize = 256;

struct Shared {
    surface: Surface,
    frame_cb: Option<u32>,
    /// The instance that registered `frame_cb` (instances are numbered by the provider); a
    /// callback is only ever delivered to, and cleared by, its owner. A failed reload leaves the
    /// old instance running, so a newer (dead) instance must not wipe its callback.
    owner: u64,
    /// Frames requested and not yet delivered.
    due: u32,
    /// The next frame number.
    next_frame: i64,
    releases: Vec<u32>,
}

/// The embedder's side of one canvas: pixels, frame clock, counters. Clone to share.
#[derive(Clone)]
pub struct CanvasHandle {
    inner: Arc<Mutex<Shared>>,
}

impl CanvasHandle {
    /// A black canvas of `w x h` (see [`oxiscript_canvas::MAX_DIM`]).
    pub fn new(w: u32, h: u32) -> Result<CanvasHandle, SizeError> {
        Ok(CanvasHandle { inner: Arc::new(Mutex::new(Shared { surface: Surface::new(w, h)?, frame_cb: None, owner: 0, due: 0, next_frame: 0, releases: Vec::new() })) })
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn width(&self) -> u32 {
        self.lock().surface.canvas().width()
    }

    pub fn height(&self) -> u32 {
        self.lock().surface.canvas().height()
    }

    /// A copy of the current pixels.
    pub fn snapshot(&self) -> Canvas {
        self.lock().surface.canvas().clone()
    }

    /// Hash of the current pixels ([`Canvas::hash`]).
    pub fn hash(&self) -> u64 {
        self.lock().surface.canvas().hash()
    }

    /// True when something was drawn since the last call.
    pub fn take_dirty(&self) -> bool {
        self.lock().surface.take_dirty()
    }

    pub fn stats(&self) -> Stats {
        self.lock().surface.stats()
    }

    /// True when the guest registered a frame callback.
    pub fn wants_frames(&self) -> bool {
        self.lock().frame_cb.is_some()
    }

    /// Asks for one more `OnFrame` (at most [`MAX_PENDING_FRAMES`] wait at once; more are ignored).
    /// Returns false when the guest has no callback or the queue is full.
    pub fn request_frame(&self) -> bool {
        let mut s = self.lock();
        if s.frame_cb.is_none() || s.due >= MAX_PENDING_FRAMES {
            return false;
        }
        s.due += 1;
        true
    }

    /// Replaces the surface with a black one of `w x h` (the size comes from the host, e.g. the
    /// `<canvas>` element); false (nothing changes) for a size over the limits.
    pub fn set_size(&self, w: u32, h: u32) -> bool {
        match Surface::new(w, h) {
            Ok(surface) => {
                self.lock().surface = surface;
                true
            }
            Err(_) => false,
        }
    }

    /// True when a requested frame waits for delivery.
    pub fn has_due(&self) -> bool {
        let s = self.lock();
        s.frame_cb.is_some() && s.due > 0
    }

    /// Frames delivered so far.
    pub fn frames_delivered(&self) -> i64 {
        self.lock().next_frame
    }
}

pub struct CanvasProvider {
    itf: Interface,
    handle: CanvasHandle,
    instances: std::sync::atomic::AtomicU64,
}

impl CanvasProvider {
    pub fn new(handle: CanvasHandle) -> CanvasProvider {
        let itf = idl::parse(idl::CANVAS_IDL).expect("bundled canvas.idl parses").remove(0);
        CanvasProvider { itf, handle, instances: std::sync::atomic::AtomicU64::new(0) }
    }
}

impl CapabilityProvider for CanvasProvider {
    fn interface(&self) -> &Interface {
        &self.itf
    }

    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn Capability> {
        // Instances are numbered. The pixels stay across instances (a reload keeps the picture until
        // the program draws again); the frame callback belongs to the instance that registered it.
        let id = self.instances.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        Box::new(CanvasCap { handle: self.handle.clone(), id })
    }
}

struct CanvasCap {
    handle: CanvasHandle,
    id: u64,
}

impl Drop for CanvasCap {
    /// An instance that goes away takes its frame callback with it (the closure died with it).
    fn drop(&mut self) {
        let mut s = self.handle.lock();
        if s.owner == self.id {
            s.frame_cb = None;
            s.due = 0;
            s.releases.clear();
        }
    }
}

fn f(args: &[Value], i: usize) -> Result<f64, HostError> {
    match args.get(i) {
        Some(Value::F64(v)) => Ok(*v),
        _ => Err(HostError::Trap("canvas: expected f64 argument".to_string())),
    }
}

fn n(args: &[Value], i: usize) -> Result<i32, HostError> {
    match args.get(i) {
        Some(Value::I32(v)) => Ok(*v),
        _ => Err(HostError::Trap("canvas: expected i32 argument".to_string())),
    }
}

impl Capability for CanvasCap {
    fn begin_turn(&mut self) {
        self.handle.lock().surface.begin_frame();
    }

    fn call(&mut self, func: &IdlFn, args: &[Value]) -> Result<Option<Value>, HostError> {
        let mut s = self.handle.lock();
        let color = |i: usize| -> Result<u32, HostError> { Ok(n(args, i)? as u32 & 0x00FF_FFFF) };
        match func.name.as_str() {
            "width" => Ok(Some(Value::I32(s.surface.canvas().width() as i32))),
            "height" => Ok(Some(Value::I32(s.surface.canvas().height() as i32))),
            "rgb" => Ok(Some(Value::I32(oxiscript_canvas::rgb(n(args, 0)? as u8, n(args, 1)? as u8, n(args, 2)? as u8) as i32))),
            "clear" => {
                s.surface.clear(color(0)?);
                Ok(None)
            }
            "pixel" => {
                s.surface.pixel(f(args, 0)?, f(args, 1)?, color(2)?);
                Ok(None)
            }
            "line" => {
                s.surface.line(f(args, 0)?, f(args, 1)?, f(args, 2)?, f(args, 3)?, color(4)?);
                Ok(None)
            }
            "rect" => {
                s.surface.rect(f(args, 0)?, f(args, 1)?, f(args, 2)?, f(args, 3)?, color(4)?, n(args, 5)? != 0);
                Ok(None)
            }
            "circle" => {
                s.surface.circle(f(args, 0)?, f(args, 1)?, f(args, 2)?, color(3)?, n(args, 4)? != 0);
                Ok(None)
            }
            "text" => {
                let Some(Value::Str(text)) = args.get(2) else {
                    return Err(HostError::Trap("canvas: expected str argument".to_string()));
                };
                s.surface.text(f(args, 0)?, f(args, 1)?, text, color(3)?, n(args, 4)?);
                Ok(None)
            }
            "dropped" => Ok(Some(Value::I32(s.surface.stats().dropped_total.min(i32::MAX as u64) as i32))),
            "on_frame" => {
                let cb = n(args, 0)? as u32;
                let mine = s.owner == self.id;
                if mine && s.releases.len() >= MAX_PENDING_RELEASES {
                    // Replaced callbacks wait for the next turn to be released; a program that
                    // keeps replacing its callback within one turn would grow this list without
                    // bound in host memory.
                    return Err(HostError::Trap(format!("canvas: on_frame replaced {MAX_PENDING_RELEASES} times without a turn in between")));
                }
                if let Some(old) = s.frame_cb.replace(cb) {
                    // another instance's closure is not ours to release
                    if mine {
                        s.releases.push(old);
                    }
                }
                if !mine {
                    // A new program (hot reload, the page visited again): its clock starts at frame
                    // 0 and frames queued for the old program are not its own (BAD ACTOR 8.Draw D-02).
                    s.next_frame = 0;
                    s.due = 0;
                    s.releases.clear();
                }
                s.owner = self.id;
                Ok(None)
            }
            other => Err(HostError::Trap(format!("canvas: unexpected call `{other}`"))),
        }
    }

    fn take_events(&mut self, max: usize) -> Vec<CallbackEvent> {
        let mut s = self.handle.lock();
        if s.owner != self.id || max == 0 || !s.releases.is_empty() || s.due == 0 {
            return Vec::new();
        }
        let Some(closure) = s.frame_cb else {
            s.due = 0;
            return Vec::new();
        };
        s.due -= 1;
        let frame = s.next_frame;
        s.next_frame += 1;
        vec![CallbackEvent { callback: "OnFrame".to_string(), closure, args: vec![Value::I64(frame)] }]
    }

    fn take_releases(&mut self, max: usize) -> Vec<u32> {
        let mut s = self.handle.lock();
        if s.owner != self.id {
            return Vec::new();
        }
        let k = max.min(s.releases.len());
        s.releases.drain(..k).collect()
    }

    fn take_fuel_cost(&mut self) -> u64 {
        self.handle.lock().surface.take_cost()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cap(w: u32, h: u32) -> (CanvasHandle, Box<dyn Capability>, Interface) {
        let h = CanvasHandle::new(w, h).unwrap();
        let p = CanvasProvider::new(h.clone());
        let c = p.instantiate(&InstanceCtx { namespace: "t".into(), seed: 0 });
        (h, c, p.itf.clone())
    }

    fn call(c: &mut Box<dyn Capability>, itf: &Interface, name: &str, args: &[Value]) -> Option<Value> {
        let func = itf.fns.iter().find(|f| f.name == name).unwrap();
        c.call(func, args).unwrap()
    }

    #[test]
    fn draws_and_reports_size() {
        let (h, mut c, itf) = cap(40, 30);
        assert_eq!(call(&mut c, &itf, "width", &[]), Some(Value::I32(40)));
        assert_eq!(call(&mut c, &itf, "height", &[]), Some(Value::I32(30)));
        assert_eq!(call(&mut c, &itf, "rgb", &[Value::I32(255), Value::I32(128), Value::I32(1)]), Some(Value::I32(0x00FF_8001)));
        call(&mut c, &itf, "rect", &[Value::F64(1.0), Value::F64(1.0), Value::F64(3.0), Value::F64(3.0), Value::I32(-1), Value::I32(1)]);
        assert_eq!(h.snapshot().get(2, 2), Some(0xFF_FFFF), "the top byte of the colour is ignored");
        assert!(h.take_dirty());
        assert!(!h.take_dirty());
    }

    #[test]
    fn nan_and_floods_never_fail_a_call() {
        let (h, mut c, itf) = cap(40, 30);
        call(&mut c, &itf, "pixel", &[Value::F64(f64::NAN), Value::F64(0.0), Value::I32(1)]);
        for _ in 0..5000 {
            call(&mut c, &itf, "pixel", &[Value::F64(1.0), Value::F64(1.0), Value::I32(1)]);
        }
        assert_eq!(call(&mut c, &itf, "dropped", &[]), Some(Value::I32(1 + (5000 - 4095))));
        c.begin_turn();
        call(&mut c, &itf, "pixel", &[Value::F64(2.0), Value::F64(2.0), Value::I32(7)]);
        assert_eq!(h.snapshot().get(2, 2), Some(7));
        assert!(c.take_fuel_cost() > 0 || h.stats().cost_frame < 4);
    }

    /// Security review 2026-12-04 (NEON-12): replacing the frame callback in a loop cannot grow
    /// host memory without bound.
    #[test]
    fn replaced_callbacks_are_bounded() {
        let (_h, mut c, itf) = cap(8, 8);
        let func = itf.fns.iter().find(|f| f.name == "on_frame").unwrap();
        let mut trapped = false;
        for i in 0..10_000 {
            if c.call(func, &[Value::I32(i)]).is_err() {
                trapped = true;
                break;
            }
        }
        assert!(trapped);
        assert!(c.take_releases(100_000).len() <= MAX_PENDING_RELEASES);
    }

    #[test]
    fn frames_are_numbered_and_bounded() {
        let (h, mut c, itf) = cap(8, 8);
        assert!(!h.request_frame(), "no callback registered");
        call(&mut c, &itf, "on_frame", &[Value::I32(77)]);
        assert!(h.wants_frames());
        for _ in 0..20 {
            h.request_frame();
        }
        let mut got = Vec::new();
        loop {
            let ev = c.take_events(8);
            if ev.is_empty() {
                break;
            }
            assert_eq!(ev.len(), 1);
            assert_eq!(ev[0].closure, 77);
            assert_eq!(ev[0].callback, "OnFrame");
            got.push(ev[0].args[0].clone());
        }
        assert_eq!(got.len(), MAX_PENDING_FRAMES as usize);
        assert_eq!(got[0], Value::I64(0));
        assert_eq!(got[7], Value::I64(7));
        // replacing the callback queues the old closure for release, and pauses events until released
        call(&mut c, &itf, "on_frame", &[Value::I32(78)]);
        h.request_frame();
        assert!(c.take_events(8).is_empty(), "events pause until the old closure is released");
        assert_eq!(c.take_releases(8), vec![77]);
        assert_eq!(c.take_events(8)[0].closure, 78);
    }

    #[test]
    fn the_callback_belongs_to_its_instance() {
        let h = CanvasHandle::new(8, 8).unwrap();
        let p = CanvasProvider::new(h.clone());
        let ctx = InstanceCtx { namespace: "t".into(), seed: 0 };
        let mut old = p.instantiate(&ctx);
        let func = p.itf.fns.iter().find(|f| f.name == "on_frame").unwrap();
        old.call(func, &[Value::I32(5)]).unwrap();
        assert!(h.wants_frames());
        // a newer instance (a reload that then failed) does not wipe or steal the callback
        let mut newer = p.instantiate(&ctx);
        assert!(h.wants_frames());
        h.request_frame();
        assert!(newer.take_events(8).is_empty(), "not its callback");
        assert_eq!(old.take_events(8).len(), 1);
        assert!(newer.take_releases(8).is_empty(), "nothing of the owner is released by another instance");
        // dropping the failed one changes nothing; dropping the owner takes the callback with it
        drop(newer);
        assert!(h.wants_frames());
        drop(old);
        assert!(!h.wants_frames());
    }
}
