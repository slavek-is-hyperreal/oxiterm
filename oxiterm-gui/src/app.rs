//! The winit window: owns the surface and `GpuSink`, forwards native events to [`Client`].

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use oxiterm_gpu::{GpuContext, GpuContextOptions, GpuSink};
use oxiterm_renderer::render::display_list::DisplayList;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

use crate::client::{self, Client};
use crate::input::{Button, Key, Mods};

/// Command-line options of the window client.
#[derive(Debug, Clone)]
pub struct Options {
    pub connect: String,
    pub page: Option<String>,
    /// Initial inner size in logical pixels.
    pub size: (u32, u32),
    /// Force the X11 backend (what the tests use under Xvfb; never opens a Wayland socket).
    pub x11: bool,
    /// Write a status file (JSON) after every received frame and at exit.
    pub report: Option<PathBuf>,
    pub exit_after: Option<Duration>,
}

enum UserEvent {
    Net,
    /// The connect thread finished (BAD ACTOR W-03: connecting never blocks the window thread).
    Connected(Result<Box<Client>, String>),
}

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    sink: GpuSink,
    ctx: Arc<GpuContext>,
}

struct App {
    opts: Options,
    proxy: EventLoopProxy<UserEvent>,
    gfx: Option<Gfx>,
    client: Option<Client>,
    mods: ModifiersState,
    started: Instant,
    presented: u64,
    first_present_ms: Option<u128>,
    first_present_rss_kb: Option<u64>,
    error: Option<String>,
    empty: DisplayList,
}

fn mods_of(m: ModifiersState) -> Mods {
    Mods { shift: m.shift_key(), ctrl: m.control_key(), alt: m.alt_key() }
}

fn key_of(k: &WKey) -> Option<Key> {
    Some(match k {
        WKey::Named(n) => match n {
            NamedKey::Tab => Key::Tab,
            NamedKey::Enter => Key::Enter,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Escape => Key::Escape,
            NamedKey::Delete => Key::Delete,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::Space => Key::Char(' '),
            _ => return None,
        },
        // The character comes from the logical key, not from `text`: with Ctrl held X11 turns the
        // text into a control character.
        WKey::Character(s) => {
            let mut it = s.chars();
            match (it.next(), it.next()) {
                (Some(c), None) => Key::Char(c),
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// Resident set size of this process in KiB (Linux), 0 elsewhere.
pub fn rss_kb() -> u64 {
    status_kb("VmRSS:")
}

fn status_kb(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines().find(|l| l.starts_with(field)).and_then(|l| {
                l.split_whitespace().nth(1).and_then(|v| v.parse().ok())
            })
        })
        .unwrap_or(0)
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => {
                let _ = write!(o, "\\u{:04x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

impl App {
    fn init_gfx(&mut self, el: &ActiveEventLoop) -> Result<(), String> {
        let attrs = Window::default_attributes()
            .with_title("OxiTerm")
            .with_inner_size(winit::dpi::LogicalSize::new(self.opts.size.0, self.opts.size.1));
        let window = Arc::new(el.create_window(attrs).map_err(|e| format!("window: {e}"))?);
        window.set_ime_allowed(true);
        let size = window.inner_size();
        let scale = window.scale_factor();

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = instance.create_surface(Arc::clone(&window)).map_err(|e| format!("surface: {e}"))?;
        let ctx = Arc::new(
            GpuContext::new_for_surface(instance, &surface, &GpuContextOptions::default())
                .map_err(|e| e.to_string())?,
        );
        let caps = ctx.surface_capabilities(&surface);
        // The shaders write straight sRGB bytes: a non-sRGB format, Bgra first (what X11 and
        // Wayland swapchains list first on most drivers).
        let format = [wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8Unorm]
            .into_iter()
            .find(|f| caps.formats.contains(f))
            .ok_or_else(|| format!("no non-sRGB swapchain format among {:?}", caps.formats))?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto),
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        ctx.configure_surface(&surface, &config).map_err(|e| e.to_string())?;
        let sink = GpuSink::try_new_with_format(Arc::clone(&ctx), scale, format).map_err(|e| e.to_string())?;

        let proxy = self.proxy.clone();
        let (url, page, phys) = (self.opts.connect.clone(), self.opts.page.clone(), (config.width, config.height));
        std::thread::Builder::new()
            .name("oxiterm-gui-connect".into())
            .spawn(move || {
                let wake = proxy.clone();
                let r = Client::connect(&url, page.as_deref(), phys, scale, move || {
                    let _ = wake.send_event(UserEvent::Net);
                });
                let _ = proxy.send_event(UserEvent::Connected(r.map(Box::new)));
            })
            .map_err(|e| format!("connect thread: {e}"))?;
        self.gfx = Some(Gfx { window, surface, config, sink, ctx });
        Ok(())
    }

    fn resized(&mut self, size: PhysicalSize<u32>) {
        let (Some(g), Some(c)) = (self.gfx.as_mut(), self.client.as_mut()) else { return };
        if size.width == 0 || size.height == 0 {
            return;
        }
        g.config.width = size.width;
        g.config.height = size.height;
        if let Err(e) = g.ctx.configure_surface(&g.surface, &g.config) {
            self.error = Some(e.to_string());
        }
        let scale = g.window.scale_factor();
        if c.resize((size.width, size.height), scale) {
            match GpuSink::try_new_with_format(Arc::clone(&g.ctx), scale, g.config.format) {
                Ok(s) => g.sink = s,
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        g.window.request_redraw();
    }

    fn redraw(&mut self) {
        let (Some(g), Some(c)) = (self.gfx.as_mut(), self.client.as_ref()) else { return };
        let frame = match g.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => {
                // Lost, outdated, timeout, occluded: reconfigure and try again on the next event.
                if let Err(e) = g.ctx.configure_surface(&g.surface, &g.config) {
                    self.error = Some(e.to_string());
                }
                g.window.request_redraw();
                return;
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let list = c.list().unwrap_or(&self.empty);
        if let Err(e) = g.sink.render_into_view(list, &view, g.config.width, g.config.height) {
            self.error = Some(e.to_string());
        }
        g.window.pre_present_notify();
        g.ctx.present(frame);
        // Errors outside every scope (the frame view, present) used to panic; now they are
        // counted by the context. Surface the latest one instead of running on silently.
        if self.error.is_none() && g.ctx.uncaptured_error_count() > 0 {
            self.error = g.ctx.last_uncaptured_error();
        }
        self.presented += 1;
        if self.first_present_ms.is_none() && c.list().is_some() {
            self.first_present_ms = Some(self.started.elapsed().as_millis());
            self.first_present_rss_kb = Some(rss_kb());
        }
        self.write_report();
    }

    fn write_report(&self) {
        let (Some(path), Some(g), Some(c)) = (&self.opts.report, &self.gfx, &self.client) else { return };
        let info = g.ctx.adapter_info();
        let texts: Vec<String> =
            c.list().map(client::text_items).unwrap_or_default().into_iter().map(|t| t.0).collect();
        let mut j = String::from("{");
        let _ = write!(
            j,
            "\"adapter\":{},\"backend\":\"{:?}\",\"device_type\":\"{:?}\",\"format\":\"{:?}\",\"scale\":{},\"width\":{},\"height\":{},\"cols\":{},\"rows\":{},\"frames_received\":{},\"presented\":{},\"first_frame_ms\":{},\"rss_kb\":{},\"rss_at_first_frame_kb\":{},\"hwm_kb\":{},\"closed\":{},\"error\":{},\"gpu_uncaptured_errors\":{},\"texts\":[",
            json_str(&info.name),
            info.backend,
            info.device_type,
            g.config.format,
            c.scale(),
            g.config.width,
            g.config.height,
            c.grid().0,
            c.grid().1,
            c.frames(),
            self.presented,
            self.first_present_ms.map_or("null".into(), |v| v.to_string()),
            rss_kb(),
            self.first_present_rss_kb.map_or("null".into(), |v| v.to_string()),
            status_kb("VmHWM:"),
            c.closed().map_or("null".into(), |x| json_str(&x.0)),
            self.error.as_deref().map_or("null".into(), json_str),
            // Since 8.3c an error outside every scope is counted, not a panic: report it.
            g.ctx.uncaptured_error_count(),
        );
        for (i, t) in texts.iter().enumerate() {
            if i > 0 {
                j.push(',');
            }
            j.push_str(&json_str(t));
        }
        j.push_str("],\"text_rects\":[");
        let items = c.list().map(client::text_items).unwrap_or_default();
        for (i, (_, _, r)) in items.iter().enumerate() {
            if i > 0 {
                j.push(',');
            }
            let _ = write!(j, "[{},{},{},{}]", r.x, r.y, r.w, r.h);
        }
        j.push_str("]}");
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, j).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        if let Err(e) = self.init_gfx(el) {
            eprintln!("oxiterm-gui: {e}");
            self.error = Some(e);
            el.exit();
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, e: UserEvent) {
        if let UserEvent::Connected(r) = e {
            match r {
                Ok(mut c) => {
                    // The window may have been resized while connecting.
                    if let Some(g) = &self.gfx {
                        c.resize((g.config.width, g.config.height), g.window.scale_factor());
                        g.window.request_redraw();
                    }
                    self.client = Some(*c);
                }
                Err(why) => {
                    eprintln!("oxiterm-gui: {why}");
                    self.error = Some(why);
                    el.exit();
                }
            }
            return;
        }
        let Some(c) = self.client.as_mut() else { return };
        if c.pump() {
            if let Some(g) = &self.gfx {
                g.window.request_redraw();
            }
        }
        if let Some(why) = c.closed() {
            eprintln!("oxiterm-gui: {}", why.0);
            if c.frames() == 0 {
                // The session never started (refused, timed out, bad handshake): exit code 3.
                self.error = Some(why.0.clone());
            }
            self.write_report();
            el.exit();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => {
                self.write_report();
                el.exit();
            }
            WindowEvent::Resized(s) => self.resized(s),
            WindowEvent::ScaleFactorChanged { .. } => {
                // A `Resized` follows with the new physical size; the sink is rebuilt there.
                if let Some(g) = &self.gfx {
                    let s = g.window.inner_size();
                    self.resized(s);
                }
            }
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::Focused(false) => {
                self.mods = ModifiersState::default();
                if let Some(c) = self.client.as_mut() {
                    c.focus_lost();
                }
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(c) = self.client.as_mut() {
                    c.cursor_moved(position.x, position.y, mods_of(self.mods));
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if let Some(c) = self.client.as_mut() {
                    c.cursor_left();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let b = match button {
                    MouseButton::Left => Button::Left,
                    MouseButton::Middle => Button::Middle,
                    MouseButton::Right => Button::Right,
                    _ => Button::Other,
                };
                if let Some(c) = self.client.as_mut() {
                    c.button(b, state == ElementState::Pressed, mods_of(self.mods));
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                    MouseScrollDelta::PixelDelta(p) => p.y,
                };
                if let Some(c) = self.client.as_mut() {
                    c.wheel(dy, mods_of(self.mods));
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed {
                    if let (Some(k), Some(c)) = (key_of(&event.logical_key), self.client.as_mut()) {
                        c.key(k, mods_of(self.mods));
                    }
                }
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                if let Some(c) = self.client.as_mut() {
                    c.text_commit(&text);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(limit) = self.opts.exit_after {
            if self.started.elapsed() >= limit {
                self.write_report();
                el.exit();
                return;
            }
            el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(50)));
        } else {
            el.set_control_flow(ControlFlow::Wait);
        }
        // Frames can arrive between user events (the wake is best effort).
        if let Some(c) = self.client.as_mut() {
            if c.pump() {
                if let Some(g) = &self.gfx {
                    g.window.request_redraw();
                }
            }
        }
    }
}

/// Runs the window until it is closed or the session ends. Returns a process exit code.
pub fn run(opts: Options) -> i32 {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    #[cfg(target_os = "linux")]
    if opts.x11 {
        use winit::platform::x11::EventLoopBuilderExtX11;
        builder.with_x11();
    }
    let event_loop = match builder.build() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("oxiterm-gui: no display: {e}");
            return 2;
        }
    };
    let mut app = App {
        proxy: event_loop.create_proxy(),
        opts,
        gfx: None,
        client: None,
        mods: ModifiersState::default(),
        started: Instant::now(),
        presented: 0,
        first_present_ms: None,
        first_present_rss_kb: None,
        error: None,
        empty: DisplayList::new(),
    };
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("oxiterm-gui: {e}");
        return 1;
    }
    i32::from(app.error.is_some()) * 3
}
