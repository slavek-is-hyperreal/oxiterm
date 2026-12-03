//! Shared headless `wgpu` context (`Instance`, `Adapter`, `Device`, `Queue`).
//!
//! Per `OxiUI`'s "one device, several users" rule (`docs/history/oxi-ui-plan-history.md`), [`GpuContext`] is owned
//! separately from [`crate::GpuSink`] (typically behind an `Arc<GpuContext>`) so that the
//! `DisplayList` renderer (Stage 5.2+), `OxiScript` GPU kernels (Stages 8.3d/8.3e), and 3D
//! rendering (Stage 9.3) all share one device and queue without CPU round-trips.
//!
//! Stage 8.3c makes the context compute-capable and keeps it safe to share:
//!
//! * **No raw device or queue.** The context never hands out `&wgpu::Device` or `&wgpu::Queue`.
//!   A co-user holding the raw device could replace the uncaptured-error handler, push a scope it
//!   never pops (`mem::forget`) or replace the device-lost callback, and every sink error would
//!   silently vanish. Co-users get [`ScopedGpu`] inside [`GpuContext::with_error_scopes`]
//!   instead: it can create resources, record and submit work, and nothing else, and only on
//!   the thread that opened the scopes (it is `!Send` and `!Sync`). Resources themselves
//!   (`Texture`, `Buffer`, pipelines) are plain values; what a co-user does with them after the
//!   closure returns runs outside any scope and is only counted.
//! * **Destroying is loud, not prevented.** Any holder of the `Arc<GpuContext>` can call
//!   [`GpuContext::destroy`]; every later call on the context, its sinks and registries then
//!   returns [`GpuError::DeviceLost`]. Hand a co-user that must not end the device for everyone
//!   something narrower than the context.
//! * **Device loss comes only from the device-lost callback**, never from the text of an error
//!   (an ordinary validation error cannot mark the shared context lost).
//! * **One handler, owned by the context.** Installed at creation by every constructor; counts
//!   uncaptured errors ([`GpuContext::uncaptured_error_count`]) instead of wgpu's default (panic).
//! * **Compute tier.** [`GpuContext::new_negotiated`] asks the adapter for compute shaders and
//!   `Rgba8Unorm` storage textures and reports what it got in [`GpuCapabilities`].

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Errors returned while creating a [`GpuContext`] or rendering a frame.
#[derive(Debug, Clone)]
pub enum GpuError {
    /// No compatible `wgpu` adapter is available on this machine/environment.
    NoAdapter(String),
    /// Creating the logical `wgpu::Device` failed.
    DeviceRequest(String),
    /// The `wgpu::Device` was lost or destroyed.
    DeviceLost(String),
    /// Surface dimensions are zero or exceed the device or safety limits.
    InvalidSurfaceSize { width: u32, height: u32, max_dim: u32 },
    /// Caller-supplied render target texture view is incompatible with the pipeline.
    InvalidTarget(String),
    /// `wgpu` reported a validation error during rendering or resource creation.
    Validation(String),
    /// `wgpu` reported an out-of-memory error during rendering or resource creation.
    OutOfMemory(String),
    /// `wgpu` reported an internal backend error during rendering or resource creation.
    Internal(String),
    /// The request needs a capability this context did not negotiate (for example a storage
    /// texture or a compute pipeline on a [`ComputeTier::GraphicsOnly`] context).
    Unsupported(String),
    /// A resource registry limit was hit (see [`crate::GpuTextureRegistry`]).
    LimitExceeded(String),
    /// Reading back the rendered texture from the GPU failed.
    Readback(String),
    /// PNG encoding or decoding failed.
    Png(String),
    /// I/O error while reading or writing a file.
    Io(String),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAdapter(msg) => write!(f, "no compatible GPU adapter available: {msg}"),
            Self::DeviceRequest(msg) => write!(f, "failed to create wgpu device: {msg}"),
            Self::DeviceLost(msg) => write!(f, "GPU device lost: {msg}"),
            Self::InvalidSurfaceSize { width, height, max_dim } => {
                write!(f, "invalid GPU surface size {width}x{height} (max dimension {max_dim})")
            }
            Self::InvalidTarget(msg) => write!(f, "invalid GPU render target: {msg}"),
            Self::Validation(msg) => write!(f, "GPU validation error: {msg}"),
            Self::OutOfMemory(msg) => write!(f, "GPU out of memory: {msg}"),
            Self::Internal(msg) => write!(f, "GPU internal error: {msg}"),
            Self::Unsupported(msg) => write!(f, "unsupported on this GPU context: {msg}"),
            Self::LimitExceeded(msg) => write!(f, "GPU resource limit exceeded: {msg}"),
            Self::Readback(msg) => write!(f, "GPU readback failed: {msg}"),
            Self::Png(msg) => write!(f, "PNG error: {msg}"),
            Self::Io(msg) => write!(f, "I/O error: {msg}"),
        }
    }
}

impl std::error::Error for GpuError {}

fn map_wgpu_error(err: wgpu::Error, lost: &OnceLock<String>) -> GpuError {
    // Loss comes only from the device-lost callback (the caller polls first). The error text is
    // never trusted for it: wgpu prefixes almost every message with `In Device::...` and embeds
    // resource labels, so an ordinary validation error ("... has been destroyed", a co-user's
    // label "device lost") would otherwise mark the SHARED context lost for good (BAD ACTOR
    // 8.3c C-01).
    if let Some(reason) = lost.get() {
        return GpuError::DeviceLost(reason.clone());
    }
    match err {
        wgpu::Error::OutOfMemory { source } => GpuError::OutOfMemory(source.to_string()),
        wgpu::Error::Validation { description, .. } => GpuError::Validation(description),
        wgpu::Error::Internal { description, .. } => GpuError::Internal(description),
    }
}

/// Options for constructing a shared [`GpuContext`].
///
/// [`Default`] selects the GLES 3.0 / WebGL2 baseline (`Features::empty()`,
/// `Limits::downlevel_webgl2_defaults()` raised to the adapter's texture resolution,
/// environment-configured backends, and no power preference). Future subsystems such as
/// `OxiScript` GPU kernels (Stage 8.3d) or 3D rendering (Stage 9.3) can request additional
/// features or higher limits through [`GpuContext::new_headless_with_options`].
#[derive(Debug, Clone)]
pub struct GpuContextOptions {
    /// Backends to enable. `None` uses `wgpu`'s environment selection (`WGPU_BACKEND`).
    pub backends: Option<wgpu::Backends>,
    /// Power preference passed to `request_adapter`.
    pub power_preference: wgpu::PowerPreference,
    /// Required `wgpu::Features` on the logical device (default: `Features::empty()`).
    pub required_features: wgpu::Features,
    /// Required `wgpu::Limits` on the logical device. `None` uses
    /// `Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())` (`GraphicsOnly`),
    /// or, in [`GpuContext::new_negotiated`] when compute is granted,
    /// `Limits::downlevel_defaults().or_worse_values_from(adapter.limits()).using_resolution(adapter.limits())`.
    /// An override below the compute floor ([`MIN_COMPUTE_INVOCATIONS`]) makes
    /// [`GpuContext::new_negotiated`] fall back to [`ComputeTier::GraphicsOnly`].
    pub required_limits: Option<wgpu::Limits>,
    /// Highest tier [`GpuContext::new_negotiated`] may select. `None` takes the best the adapter
    /// offers (within the requested limits, see `required_limits`); `Some(ComputeTier::GraphicsOnly)` forces the 5.2 baseline (used to prove the
    /// goldens do not depend on compute support). Ignored by the non-negotiated constructors,
    /// which are always `GraphicsOnly`.
    pub max_tier: Option<ComputeTier>,
}

impl Default for GpuContextOptions {
    fn default() -> Self {
        Self {
            backends: None,
            power_preference: wgpu::PowerPreference::None,
            required_features: wgpu::Features::empty(),
            required_limits: None,
            max_tier: None,
        }
    }
}

/// What a [`GpuContext`] can do beyond drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ComputeTier {
    /// Vertex and fragment shaders only (the GLES 3.0 / WebGL2 baseline of Stage 5.2).
    GraphicsOnly,
    /// Compute shaders plus write-only `Rgba8Unorm` storage textures, with the WebGPU
    /// downlevel limits (clamped to the adapter).
    Compute,
}

/// What [`GpuContext::new_negotiated`] found and granted. Read it with
/// [`GpuContext::capabilities`].
#[derive(Debug, Clone)]
pub struct GpuCapabilities {
    /// The tier this context runs at.
    pub tier: ComputeTier,
    /// What the adapter alone could have given (equal to `tier` unless the caller capped it with
    /// [`GpuContextOptions::max_tier`] or asked for limits below the compute floor).
    pub adapter_tier: ComputeTier,
    /// Why this context is not [`ComputeTier::Compute`] although compute was asked for: the
    /// adapter cannot (then `adapter_tier` is `GraphicsOnly` too) or the requested limits
    /// ([`GpuContextOptions::required_limits`]) are below the compute floor
    /// ([`MIN_COMPUTE_INVOCATIONS`]). `None` when nothing refused compute.
    pub compute_refusal: Option<String>,
    /// The limits requested for the device (the device may report the same or tighter).
    pub limits: wgpu::Limits,
}

/// Counters shared with the device callbacks. Owned by the context; nothing else can reach the
/// handler that feeds them.
#[derive(Default)]
struct ErrorLog {
    uncaptured: AtomicU64,
    last: Mutex<Option<String>>,
}

/// Longest uncaptured-error message kept (the count is exact, the text is truncated).
const MAX_LAST_ERROR_BYTES: usize = 1024;

impl ErrorLog {
    fn record(&self, err: &wgpu::Error) {
        self.uncaptured.fetch_add(1, Ordering::SeqCst);
        let mut text = err.to_string();
        if text.len() > MAX_LAST_ERROR_BYTES {
            let mut cut = MAX_LAST_ERROR_BYTES;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
        }
        if let Ok(mut last) = self.last.lock() {
            *last = Some(text);
        }
    }
}

/// Smallest compute limits [`ComputeTier::Compute`] promises: an 8x8 workgroup (what the
/// kernels of this crate use), one storage texture and at least one workgroup per dimension.
/// The WebGPU downlevel defaults are far above it; an adapter or an override below it is
/// `GraphicsOnly` (BAD ACTOR 8.3c C-06).
pub const MIN_COMPUTE_INVOCATIONS: u32 = 64;
/// See [`MIN_COMPUTE_INVOCATIONS`].
pub const MIN_COMPUTE_WORKGROUP_XY: u32 = 8;

/// Why `limits` are too small for [`ComputeTier::Compute`] (`None` when they are enough). Pure,
/// so odd adapter limits (zero, below downlevel) are unit-tested without a GPU.
pub(crate) fn limits_compute_refusal(l: &wgpu::Limits) -> Option<String> {
    if l.max_compute_invocations_per_workgroup < MIN_COMPUTE_INVOCATIONS
        || l.max_compute_workgroup_size_x < MIN_COMPUTE_WORKGROUP_XY
        || l.max_compute_workgroup_size_y < MIN_COMPUTE_WORKGROUP_XY
        || l.max_compute_workgroup_size_z == 0
        || l.max_compute_workgroups_per_dimension == 0
        || l.max_storage_textures_per_shader_stage == 0
    {
        return Some(format!(
            "compute limits too small (invocations {}, workgroup {}x{}x{}, workgroups per dimension {}, storage textures {}; \
             need at least {MIN_COMPUTE_INVOCATIONS} invocations, {MIN_COMPUTE_WORKGROUP_XY}x{MIN_COMPUTE_WORKGROUP_XY}x1, 1, 1)",
            l.max_compute_invocations_per_workgroup,
            l.max_compute_workgroup_size_x,
            l.max_compute_workgroup_size_y,
            l.max_compute_workgroup_size_z,
            l.max_compute_workgroups_per_dimension,
            l.max_storage_textures_per_shader_stage,
        ));
    }
    None
}

/// Why `adapter` cannot give [`ComputeTier::Compute`] (`None` when it can).
fn adapter_compute_refusal(adapter: &wgpu::Adapter) -> Option<String> {
    let down = adapter.get_downlevel_capabilities();
    if !down.flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS) {
        return Some("adapter has no compute shader support".into());
    }
    let usages = adapter.get_texture_format_features(wgpu::TextureFormat::Rgba8Unorm).allowed_usages;
    if !usages.contains(wgpu::TextureUsages::STORAGE_BINDING) {
        return Some("Rgba8Unorm is not usable as a storage texture".into());
    }
    limits_compute_refusal(&adapter.limits()).map(|why| format!("adapter: {why}"))
}

/// Shared GPU context holding the `wgpu` instance, adapter, device, and queue.
///
/// Created headless (no window or display handle required). Pass `Arc<GpuContext>` to
/// [`crate::GpuSink::new`] and any future GPU subsystems so they share resources on one device.
pub struct GpuContext {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    info: wgpu::AdapterInfo,
    device_lost: Arc<OnceLock<String>>,
    errors: Arc<ErrorLog>,
    caps: GpuCapabilities,
    readbacks: AtomicU64,
}

impl GpuContext {
    /// Creates a headless GPU context synchronously with default WebGL2-level options.
    ///
    /// Respects standard `wgpu` / Vulkan environment variables (such as `WGPU_BACKEND` or Mesa's
    /// software Vulkan ICD) and never opens `/dev/dri`, `/dev/fb*`, or `/dev/input` directly.
    /// Returns `Err(GpuError::NoAdapter(_))` when no adapter exists.
    pub fn new_headless() -> Result<Self, GpuError> {
        Self::new_headless_with_options(&GpuContextOptions::default())
    }

    /// Creates a headless GPU context synchronously with custom [`GpuContextOptions`].
    pub fn new_headless_with_options(options: &GpuContextOptions) -> Result<Self, GpuError> {
        pollster::block_on(Self::new_headless_with_options_async(options))
    }

    /// Convenience helper returning `None` when no adapter is available.
    pub fn try_new_headless() -> Option<Self> {
        Self::new_headless().ok()
    }

    /// Creates a headless GPU context asynchronously with default WebGL2-level options.
    pub async fn new_headless_async() -> Result<Self, GpuError> {
        Self::new_headless_with_options_async(&GpuContextOptions::default()).await
    }

    /// Creates a headless GPU context asynchronously with custom [`GpuContextOptions`].
    pub async fn new_headless_with_options_async(
        options: &GpuContextOptions,
    ) -> Result<Self, GpuError> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        if let Some(backends) = options.backends {
            desc.backends = backends;
        }
        let instance = wgpu::Instance::new(desc);
        Self::from_instance_async(instance, None, options, false).await
    }

    /// Creates a headless context that asks the adapter for [`ComputeTier::Compute`]
    /// (compute shaders and `Rgba8Unorm` storage textures) and falls back to
    /// [`ComputeTier::GraphicsOnly`] (the exact limits of [`Self::new_headless`]) when the adapter
    /// cannot, or when a [`GpuContextOptions::required_limits`] override is below the compute
    /// floor (then with those limits). [`GpuContextOptions::max_tier`] can cap the result. See [`Self::capabilities`].
    pub fn new_negotiated(options: &GpuContextOptions) -> Result<Self, GpuError> {
        pollster::block_on(Self::new_negotiated_async(options))
    }

    /// Asynchronous [`Self::new_negotiated`].
    pub async fn new_negotiated_async(options: &GpuContextOptions) -> Result<Self, GpuError> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        if let Some(backends) = options.backends {
            desc.backends = backends;
        }
        let instance = wgpu::Instance::new(desc);
        Self::from_instance_async(instance, None, options, true).await
    }

    /// Creates a context on a caller-built `instance` whose adapter can present to `surface`
    /// (window mode, Stage 5.3). The caller creates the instance (with its display handle) and the
    /// surface, so this crate stays free of any windowing dependency. Existing constructors and
    /// accessors are unchanged.
    pub fn new_for_surface(
        instance: wgpu::Instance,
        surface: &wgpu::Surface<'_>,
        options: &GpuContextOptions,
    ) -> Result<Self, GpuError> {
        pollster::block_on(Self::from_instance_async(instance, Some(surface), options, false))
    }

    async fn from_instance_async(
        instance: wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
        options: &GpuContextOptions,
        negotiate: bool,
    ) -> Result<Self, GpuError> {
        // Try the environment's default adapter first; fall back to software/fallback adapters
        // (e.g. Mesa lavapipe in headless CI) if no default hardware adapter is returned.
        let adapter = match instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: options.power_preference,
                force_fallback_adapter: false,
                compatible_surface: surface,
                ..Default::default()
            })
            .await
        {
            Ok(a) => a,
            Err(first_err) => instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: options.power_preference,
                    force_fallback_adapter: true,
                    compatible_surface: surface,
                    ..Default::default()
                })
                .await
                .map_err(|fallback_err| {
                    GpuError::NoAdapter(format!("{first_err}; fallback: {fallback_err}"))
                })?,
        };

        let info = adapter.get_info();

        let mut compute_refusal = adapter_compute_refusal(&adapter);
        let adapter_tier =
            if compute_refusal.is_none() { ComputeTier::Compute } else { ComputeTier::GraphicsOnly };
        let mut tier = if negotiate && options.max_tier != Some(ComputeTier::GraphicsOnly) {
            adapter_tier
        } else {
            ComputeTier::GraphicsOnly
        };
        let required_limits = options.required_limits.clone().unwrap_or_else(|| match tier {
            // By default stay within GLES 3.0 / WebGL2 downlevel limits (raising texture
            // resolution limits to whatever the adapter supports): exactly the 5.2 baseline.
            ComputeTier::GraphicsOnly => {
                wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())
            }
            ComputeTier::Compute => wgpu::Limits::downlevel_defaults()
                .or_worse_values_from(&adapter.limits())
                .using_resolution(adapter.limits()),
        });
        // The tier is a promise about the device that will exist, so it is checked against the
        // limits finally requested (a caller's override included), not only the adapter's.
        if tier == ComputeTier::Compute {
            if let Some(why) = limits_compute_refusal(&required_limits) {
                tier = ComputeTier::GraphicsOnly;
                compute_refusal = Some(format!("requested limits: {why}"));
            }
        }
        let caps = GpuCapabilities {
            tier,
            adapter_tier,
            compute_refusal,
            limits: required_limits.clone(),
        };

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("oxiterm-gpu-device"),
                required_features: options.required_features,
                required_limits,
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                trace: wgpu::Trace::Off,
            })
            .await
            .map_err(|e| GpuError::DeviceRequest(e.to_string()))?;

        let device_lost = Arc::new(OnceLock::new());
        let lost_flag = Arc::clone(&device_lost);
        device.set_device_lost_callback(move |reason, msg| {
            let _ = lost_flag.set(format!("{reason:?}: {msg}"));
        });

        // The one uncaptured-error handler of this device. wgpu's default handler panics; ours
        // counts. No public API can replace it (the raw device is never handed out).
        let errors = Arc::new(ErrorLog::default());
        let log = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| log.record(&e)));

        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            info,
            device_lost,
            errors,
            caps,
            readbacks: AtomicU64::new(0),
        })
    }

    /// Returns `true` if the underlying `wgpu::Device` has been lost or destroyed.
    pub fn is_device_lost(&self) -> bool {
        self.device_lost.get().is_some()
    }

    /// Returns `Err(GpuError::DeviceLost(_))` if the device has been lost or destroyed.
    pub fn check_device_lost(&self) -> Result<(), GpuError> {
        if let Some(reason) = self.device_lost.get() {
            return Err(GpuError::DeviceLost(reason.clone()));
        }
        Ok(())
    }

    /// Runs `f` inside thread-local `wgpu` error scopes (`Internal`, `OutOfMemory`, `Validation`)
    /// so errors are captured and returned as [`GpuError`] rather than panicking or leaking into a
    /// co-user's scope or the uncaptured-error handler. `f` gets a [`ScopedGpu`], the only way
    /// for a co-user to create resources and submit work. Scopes nest; a panic in `f` pops them
    /// (their guards drop in LIFO order).
    ///
    /// Blocks on the three scope results; use [`Self::with_error_scopes_async`] where blocking
    /// is not possible (a browser main thread).
    pub fn with_error_scopes<T>(
        &self,
        f: impl FnOnce(&ScopedGpu<'_>) -> Result<T, GpuError>,
    ) -> Result<T, GpuError> {
        self.scoped(|| f(&ScopedGpu::new(self)))
    }

    /// Asynchronous twin of [`Self::with_error_scopes`]: `f` runs synchronously between the push
    /// and the pop (wgpu error scopes are thread-local, so no `.await` may sit between them);
    /// only the collection of the three scope results is awaited.
    pub async fn with_error_scopes_async<T>(
        &self,
        f: impl FnOnce(&ScopedGpu<'_>) -> Result<T, GpuError>,
    ) -> Result<T, GpuError> {
        self.check_device_lost()?;
        let s_int = self.device.push_error_scope(wgpu::ErrorFilter::Internal);
        let s_oom = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let s_val = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let res = f(&ScopedGpu::new(self));
        // The pops take effect now, in LIFO order; only the answers are awaited.
        let val_fut = s_val.pop();
        let oom_fut = s_oom.pop();
        let int_fut = s_int.pop();
        let val_err = val_fut.await;
        let oom_err = oom_fut.await;
        let int_err = int_fut.await;
        self.finish_scopes(res, val_err.or(oom_err).or(int_err))
    }

    fn finish_scopes<T>(
        &self,
        res: Result<T, GpuError>,
        captured: Option<wgpu::Error>,
    ) -> Result<T, GpuError> {
        if let Some(wgpu_err) = captured {
            let _ = self.device.poll(wgpu::PollType::Poll);
            return Err(map_wgpu_error(wgpu_err, &self.device_lost));
        }
        if res.is_err() {
            let _ = self.device.poll(wgpu::PollType::Poll);
        }
        // A device lost while `f` ran (another thread's `destroy()`, a driver reset noticed by a
        // poll inside `f`) means the work `f` submitted never ran: never report it as `Ok`
        // (BAD ACTOR 8.3c C-11).
        self.check_device_lost()?;
        res
    }

    /// Crate-internal scope runner for code that already holds the raw device (the sink).
    pub(crate) fn scoped<T>(
        &self,
        f: impl FnOnce() -> Result<T, GpuError>,
    ) -> Result<T, GpuError> {
        self.check_device_lost()?;
        let s_int = self.device.push_error_scope(wgpu::ErrorFilter::Internal);
        let s_oom = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let s_val = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let res = f();
        // Pop in strict LIFO order matching push order.
        let val_err = pollster::block_on(s_val.pop());
        let oom_err = pollster::block_on(s_oom.pop());
        let int_err = pollster::block_on(s_int.pop());
        self.finish_scopes(res, val_err.or(oom_err).or(int_err))
    }

    /// Runs `f` inside `wgpu` error scopes even if the device is already lost, returning both the
    /// result of `f` and any captured error (used by non-fallible constructors such as
    /// [`crate::GpuSink::new`]).
    pub(crate) fn capture_error_scopes<T>(&self, f: impl FnOnce() -> T) -> (T, Option<GpuError>) {
        let s_int = self.device.push_error_scope(wgpu::ErrorFilter::Internal);
        let s_oom = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let s_val = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let val = f();
        let val_err = pollster::block_on(s_val.pop());
        let oom_err = pollster::block_on(s_oom.pop());
        let int_err = pollster::block_on(s_int.pop());
        let err = if let Some(reason) = self.device_lost.get() {
            Some(GpuError::DeviceLost(reason.clone()))
        } else if let Some(wgpu_err) = val_err.or(oom_err).or(int_err) {
            let _ = self.device.poll(wgpu::PollType::Poll);
            Some(map_wgpu_error(wgpu_err, &self.device_lost))
        } else {
            None
        };
        (val, err)
    }

    /// The underlying `wgpu::Instance` (it cannot reach the device).
    pub fn instance(&self) -> &wgpu::Instance {
        &self.instance
    }

    /// The selected `wgpu::Adapter` (a second `request_device` on it yields an unrelated device).
    pub fn adapter(&self) -> &wgpu::Adapter {
        &self.adapter
    }

    /// The device handle for crate-internal users (never public, see the module docs).
    pub(crate) fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// The queue for crate-internal users.
    pub(crate) fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// Releases the device: all later calls on this context, its sinks and its registries return
    /// [`GpuError::DeviceLost`]. Also how tests (and an owner shutting down) lose a device on
    /// purpose.
    pub fn destroy(&self) {
        self.device.destroy();
        // The device-lost callback runs from a poll; do it now so `is_device_lost` is true on return.
        let _ = self.device.poll(wgpu::PollType::Poll);
    }

    /// The tier granted and the limits requested (see [`GpuCapabilities`]).
    pub fn capabilities(&self) -> &GpuCapabilities {
        &self.caps
    }

    /// Shorthand for `capabilities().tier`.
    pub fn tier(&self) -> ComputeTier {
        self.caps.tier
    }

    /// How many errors reached the context's uncaptured-error handler (errors that no error scope
    /// caught). Healthy use keeps this at zero: every public call runs in scopes.
    pub fn uncaptured_error_count(&self) -> u64 {
        self.errors.uncaptured.load(Ordering::SeqCst)
    }

    /// Text of the latest uncaptured error (truncated to 1 KiB), if any.
    pub fn last_uncaptured_error(&self) -> Option<String> {
        self.errors.last.lock().ok().and_then(|g| g.clone())
    }

    /// Number of GPU-to-CPU texture readbacks this context has performed (sink frames and
    /// registry reads). A compute-then-draw pipeline must not add any until its final frame.
    pub fn readback_count(&self) -> u64 {
        self.readbacks.load(Ordering::SeqCst)
    }

    pub(crate) fn note_readback(&self) {
        self.readbacks.fetch_add(1, Ordering::SeqCst);
    }

    /// Window-surface capabilities for the adapter of this context (Stage 5.3).
    pub fn surface_capabilities(&self, surface: &wgpu::Surface<'_>) -> wgpu::SurfaceCapabilities {
        surface.get_capabilities(&self.adapter)
    }

    /// Configures `surface` on this context's device. Errors come back as [`GpuError`].
    pub fn configure_surface(
        &self,
        surface: &wgpu::Surface<'_>,
        config: &wgpu::SurfaceConfiguration,
    ) -> Result<(), GpuError> {
        self.scoped(|| {
            surface.configure(&self.device, config);
            Ok(())
        })
    }

    /// Presents a surface frame obtained from `surface.get_current_texture()`.
    pub fn present(&self, frame: wgpu::SurfaceTexture) {
        self.queue.present(frame);
    }

    /// Metadata about the active adapter (name, backend, device type, driver).
    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.info
    }

    /// Effective device limits.
    pub fn limits(&self) -> wgpu::Limits {
        self.device.limits()
    }
}

/// The part of the device a co-user may use inside [`GpuContext::with_error_scopes`]: create
/// resources, record and submit work, wait for the queue. It has no way to install or replace
/// an error handler, push an error scope, set the device-lost callback or destroy the device.
///
/// Compute entry points check the tier first: on a [`ComputeTier::GraphicsOnly`] context
/// [`Self::create_compute_pipeline`] returns [`GpuError::Unsupported`] instead of reaching wgpu.
///
/// It is neither `Send` nor `Sync`: wgpu error scopes belong to one thread, so a call made from
/// another thread (a `std::thread::scope` spawned inside the closure) would escape every scope,
/// be counted by the context's handler and leave [`GpuContext::with_error_scopes`] returning
/// `Ok` (BAD ACTOR 8.3c C-02).
pub struct ScopedGpu<'a> {
    ctx: &'a GpuContext,
    _one_thread: std::marker::PhantomData<*const ()>,
}

impl<'a> ScopedGpu<'a> {
    fn new(ctx: &'a GpuContext) -> Self {
        Self { ctx, _one_thread: std::marker::PhantomData }
    }
}

impl ScopedGpu<'_> {
    /// Tier of the context.
    pub fn tier(&self) -> ComputeTier {
        self.ctx.caps.tier
    }

    /// Effective device limits.
    pub fn limits(&self) -> wgpu::Limits {
        self.ctx.device.limits()
    }

    pub fn create_texture(&self, desc: &wgpu::TextureDescriptor<'_>) -> wgpu::Texture {
        self.ctx.device.create_texture(desc)
    }

    pub fn create_buffer(&self, desc: &wgpu::BufferDescriptor<'_>) -> wgpu::Buffer {
        self.ctx.device.create_buffer(desc)
    }

    pub fn create_sampler(&self, desc: &wgpu::SamplerDescriptor<'_>) -> wgpu::Sampler {
        self.ctx.device.create_sampler(desc)
    }

    pub fn create_shader_module(&self, desc: wgpu::ShaderModuleDescriptor<'_>) -> wgpu::ShaderModule {
        self.ctx.device.create_shader_module(desc)
    }

    pub fn create_bind_group_layout(
        &self,
        desc: &wgpu::BindGroupLayoutDescriptor<'_>,
    ) -> wgpu::BindGroupLayout {
        self.ctx.device.create_bind_group_layout(desc)
    }

    pub fn create_bind_group(&self, desc: &wgpu::BindGroupDescriptor<'_>) -> wgpu::BindGroup {
        self.ctx.device.create_bind_group(desc)
    }

    pub fn create_pipeline_layout(
        &self,
        desc: &wgpu::PipelineLayoutDescriptor<'_>,
    ) -> wgpu::PipelineLayout {
        self.ctx.device.create_pipeline_layout(desc)
    }

    pub fn create_render_pipeline(
        &self,
        desc: &wgpu::RenderPipelineDescriptor<'_>,
    ) -> wgpu::RenderPipeline {
        self.ctx.device.create_render_pipeline(desc)
    }

    /// Creates a compute pipeline; [`GpuError::Unsupported`] unless the tier is
    /// [`ComputeTier::Compute`].
    pub fn create_compute_pipeline(
        &self,
        desc: &wgpu::ComputePipelineDescriptor<'_>,
    ) -> Result<wgpu::ComputePipeline, GpuError> {
        if self.ctx.caps.tier != ComputeTier::Compute {
            return Err(GpuError::Unsupported(
                "compute pipelines need a ComputeTier::Compute context".into(),
            ));
        }
        Ok(self.ctx.device.create_compute_pipeline(desc))
    }

    pub fn create_command_encoder(&self, label: Option<&str>) -> wgpu::CommandEncoder {
        self.ctx.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label })
    }

    /// Submits finished command buffers to the shared queue.
    pub fn submit(
        &self,
        buffers: impl IntoIterator<Item = wgpu::CommandBuffer>,
    ) -> wgpu::SubmissionIndex {
        self.ctx.queue.submit(buffers)
    }

    pub fn write_buffer(&self, buffer: &wgpu::Buffer, offset: u64, data: &[u8]) {
        self.ctx.queue.write_buffer(buffer, offset, data);
    }

    pub fn write_texture(
        &self,
        texture: wgpu::TexelCopyTextureInfo<'_>,
        data: &[u8],
        layout: wgpu::TexelCopyBufferLayout,
        size: wgpu::Extent3d,
    ) {
        self.ctx.queue.write_texture(texture, data, layout, size);
    }

    /// Waits until the work submitted so far has finished.
    pub fn wait_idle(&self) -> Result<(), GpuError> {
        self.ctx
            .device
            .poll(wgpu::PollType::Wait { submission_index: None, timeout: None })
            .map(|_| ())
            .map_err(|e| GpuError::Internal(e.to_string()))
    }
}


impl fmt::Debug for GpuContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GpuContext")
            .field("adapter", &self.info.name)
            .field("backend", &self.info.backend)
            .field("device_type", &self.info.device_type)
            .field("tier", &self.caps.tier)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::{limits_compute_refusal, map_wgpu_error, MIN_COMPUTE_INVOCATIONS};
    use std::sync::OnceLock;

    /// Odd adapter limits (zero, below downlevel) cannot be faked on lavapipe; the decision is a
    /// pure function of the limits, tested here (BAD ACTOR 8.3c C-06).
    #[test]
    fn compute_floor_on_odd_limits() {
        assert_eq!(limits_compute_refusal(&wgpu::Limits::downlevel_defaults()), None);
        assert_eq!(limits_compute_refusal(&wgpu::Limits::default()), None);
        assert!(limits_compute_refusal(&wgpu::Limits::downlevel_webgl2_defaults()).is_some());
        let base = wgpu::Limits::downlevel_defaults();
        let cases: [fn(&mut wgpu::Limits); 7] = [
            |l| l.max_compute_invocations_per_workgroup = 0,
            |l| l.max_compute_invocations_per_workgroup = MIN_COMPUTE_INVOCATIONS - 1,
            |l| l.max_compute_workgroup_size_x = 4,
            |l| l.max_compute_workgroup_size_y = 0,
            |l| l.max_compute_workgroup_size_z = 0,
            |l| l.max_compute_workgroups_per_dimension = 0,
            |l| l.max_storage_textures_per_shader_stage = 0,
        ];
        for (i, edit) in cases.iter().enumerate() {
            let mut l = base.clone();
            edit(&mut l);
            assert!(limits_compute_refusal(&l).is_some(), "case {i}");
        }
        // Exactly at the floor is enough.
        let mut l = base;
        l.max_compute_invocations_per_workgroup = MIN_COMPUTE_INVOCATIONS;
        l.max_compute_workgroup_size_x = 8;
        l.max_compute_workgroup_size_y = 8;
        l.max_compute_workgroup_size_z = 1;
        l.max_compute_workgroups_per_dimension = 1;
        l.max_storage_textures_per_shader_stage = 1;
        assert_eq!(limits_compute_refusal(&l), None);
    }

    /// C-01: error text never sets the lost flag.
    #[test]
    fn error_text_never_marks_the_device_lost() {
        let lost = OnceLock::new();
        for text in ["In Device::create_bind_group: texture has been destroyed", "device lost", "Device is invalid"] {
            let err = wgpu::Error::Validation { source: Box::new(std::fmt::Error), description: text.into() };
            assert!(matches!(map_wgpu_error(err, &lost), super::GpuError::Validation(_)), "{text}");
            assert!(lost.get().is_none(), "{text}");
        }
        let _ = lost.set("Destroyed: gone".to_string());
        let err = wgpu::Error::Validation { source: Box::new(std::fmt::Error), description: "x".into() };
        assert!(matches!(map_wgpu_error(err, &lost), super::GpuError::DeviceLost(_)));
    }
}
