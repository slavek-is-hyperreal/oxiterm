//! O-6 measurement: the smallest possible winit + wgpu window (clears the swapchain, no OxiTerm
//! code, no network). Prints startup time and RSS once the first frame is presented and again
//! 1.5 s later. Run it only under a display you own (`xvfb-run`, see scripts/gui-test.sh).
//!
//!     xvfb-run -a cargo run --release -p oxiterm-gui --example minimal_window

use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

struct S {
    t0: Instant,
    w: Option<Arc<Window>>,
    surface: Option<wgpu::Surface<'static>>,
    dev: Option<(wgpu::Device, wgpu::Queue, wgpu::SurfaceConfiguration)>,
    first: Option<Instant>,
    done_first: bool,
}

impl ApplicationHandler for S {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        let w = Arc::new(el.create_window(Window::default_attributes().with_inner_size(winit::dpi::LogicalSize::new(800, 480))).unwrap());
        let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = inst.create_surface(Arc::clone(&w)).unwrap();
        let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
        let sz = w.inner_size();
        let mut cfg = surface.get_default_config(&adapter, sz.width, sz.height).unwrap();
        cfg.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&device, &cfg);
        eprintln!("adapter: {:?}", adapter.get_info());
        self.dev = Some((device, queue, cfg));
        self.surface = Some(surface);
        w.request_redraw();
        self.w = Some(w);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        if let WindowEvent::RedrawRequested = ev {
            let (device, queue, _) = self.dev.as_ref().unwrap();
            let surface = self.surface.as_ref().unwrap();
            if let wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) = surface.get_current_texture() {
                let view = t.texture.create_view(&Default::default());
                let mut enc = device.create_command_encoder(&Default::default());
                drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLUE), store: wgpu::StoreOp::Store },
                    })],
                    ..Default::default()
                }));
                queue.submit([enc.finish()]);
                queue.present(t);
            }
            if !self.done_first {
                self.done_first = true;
                self.first = Some(Instant::now());
                println!("first_frame_ms={} rss_kb={}", self.t0.elapsed().as_millis(), oxiterm_gui::app::rss_kb());
            }
            self.w.as_ref().unwrap().request_redraw();
        }
        if let Some(f) = self.first {
            if f.elapsed() > Duration::from_millis(1500) {
                println!("after_1.5s rss_kb={}", oxiterm_gui::app::rss_kb());
                el.exit();
            }
        }
        el.set_control_flow(ControlFlow::Poll);
    }
}

fn main() {
    let el = EventLoop::new().unwrap();
    let mut s = S { t0: Instant::now(), w: None, surface: None, dev: None, first: None, done_first: false };
    el.run_app(&mut s).unwrap();
}
