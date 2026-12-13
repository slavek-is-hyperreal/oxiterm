//! Cache registries for media playback and graphics generation.
//!
//! Provides FIFO-eviction caches for images, SVG trees, Lottie animations, and
//! processes video rendering streams via external tools such as FFmpeg.
//!
//! Everything that needs threads, the filesystem, a clock or C bindings (rlottie, resvg, ffmpeg)
//! is behind the `native-media` feature; `PlaybackRegistry`'s pure toggle/hover state (`.riv`)
//! is always available.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
#[cfg(feature = "native-media")]
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, RwLock,
};

/// Cache lookup key for rendered graphic assets.
#[derive(Hash, PartialEq, Eq, Clone, Debug)]
pub struct CacheKey {
    /// Absolute or relative path to the source file.
    pub path: PathBuf,
    /// Requested output width in pixels.
    pub width_px: u32,
    /// Requested output height in pixels.
    pub height_px: u32,
    /// Optional frame index (used for animations/video files).
    pub frame_idx: Option<usize>,
}

/// The serialization format used to emit graphics in terminal-compatible sequences.
#[derive(Clone, Debug)]
pub enum GraphicFormat {
    /// Sixel graphic format stream sequence.
    Sixel(Vec<u8>),
    /// Kitty Graphics Protocol escape command sequence.
    Kitty(Vec<u8>),
}

/// Cached graphical representation value.
#[derive(Clone, Debug)]
pub struct CacheValue {
    /// Format and payload byte sequence.
    pub format: GraphicFormat,
}

/// A wrapper around rlottie `Animation` that makes it safe to share across threads.
#[cfg(feature = "native-media")]
pub struct SafeAnimation {
    /// The underlying rlottie Animation instance.
    pub anim: rlottie::Animation,
}
#[cfg(feature = "native-media")]
unsafe impl Send for SafeAnimation {}

/// Playback tracking state of an animated or interactive media asset.
#[derive(Clone)]
pub struct PlaybackState {
    /// Timestamp when media rendering started (native media only: lottie frame pacing; the pure
    /// build has no clock).
    #[cfg(feature = "native-media")]
    pub start_time: std::time::Instant,
    /// Is the user cursor currently hovering over this element.
    pub hover: bool,
    /// Is the element currently clicked or pressed.
    pub click_active: bool,
    /// Coordinates of the last click (column, row).
    pub click_coord: Option<(u16, u16)>,
    /// State toggle switcher state (e.g. play/pause).
    pub toggled: bool,
}

/// Registry storing the state of playing media instances, **per owner** (BAD ACTOR 7.6 F-12): every
/// method takes a `scope` (the session id; see `TerminalProfile::playback_scope`), so one visitor's
/// hover, click or toggle is never seen by another session showing the same file. Only
/// content-derived caches (the Lottie parse, the Rive raster, `AssetCache`) are shared.
pub struct PlaybackRegistry {
    states: Mutex<HashMap<(u64, PathBuf), PlaybackState>>,
}

impl PlaybackRegistry {
    /// Entries kept in all; at the cap the entries of every other scope are dropped.
    const MAX_ENTRIES: usize = 4096;

    /// Returns the global thread-safe singleton instance of the registry.
    pub fn get() -> &'static Self {
        static INSTANCE: OnceLock<PlaybackRegistry> = OnceLock::new();
        INSTANCE.get_or_init(|| Self {
            states: Mutex::new(HashMap::new()),
        })
    }

    fn fresh() -> PlaybackState {
        PlaybackState {
            #[cfg(feature = "native-media")]
            start_time: std::time::Instant::now(),
            hover: false,
            click_active: false,
            click_coord: None,
            toggled: false,
        }
    }

    /// Fetches the playback state of `path` for `scope`, creating a default one if missing.
    pub fn get_or_create(&self, scope: u64, path: &Path) -> PlaybackState {
        let mut lock = self.states.lock().unwrap();
        let key = (scope, path.to_path_buf());
        if let Some(state) = lock.get(&key) {
            return state.clone();
        }
        if lock.len() >= Self::MAX_ENTRIES {
            lock.retain(|(s, _), _| *s == scope);
            if lock.len() >= Self::MAX_ENTRIES {
                lock.clear();
            }
        }
        let state = Self::fresh();
        lock.insert(key, state.clone());
        state
    }

    /// Forgets everything of a scope (its session ended).
    pub fn drop_scope(&self, scope: u64) {
        self.states.lock().unwrap().retain(|(s, _), _| *s != scope);
    }

    /// Fetches or parses a Lottie animation (content cache shared by every session: see
    /// [`LottieCache`]); `None` when the file is missing or rejected.
    #[cfg(feature = "native-media")]
    pub fn get_or_load_lottie(&self, path: &Path) -> Option<Arc<Mutex<SafeAnimation>>> {
        LottieCache::get().get_or_load(path)
    }

    /// Sets the hover flag of a registered playback state. Returns `true` when the flag changed.
    pub fn set_hover(&self, scope: u64, path: &Path, hover: bool) -> bool {
        let mut lock = self.states.lock().unwrap();
        if let Some(state) = lock.get_mut(&(scope, path.to_path_buf())) {
            let changed = state.hover != hover;
            state.hover = hover;
            changed
        } else {
            false
        }
    }

    /// Sets the click state parameters of a registered playback instance.
    pub fn set_click(&self, scope: u64, path: &Path, active: bool, coord: Option<(u16, u16)>) {
        let mut lock = self.states.lock().unwrap();
        if let Some(state) = lock.get_mut(&(scope, path.to_path_buf())) {
            state.click_active = active;
            state.click_coord = coord;
            if active {
                state.toggled = !state.toggled;
            }
        }
    }
}

/// Largest Lottie file parsed (a parsed JSON tree takes several times its size).
#[cfg(feature = "native-media")]
pub const MAX_LOTTIE_BYTES: u64 = 4 * 1024 * 1024;

/// Most vertices in one bezier path, and in the whole document.
#[cfg(feature = "native-media")]
pub const MAX_PATH_VERTICES: usize = 5_000;
#[cfg(feature = "native-media")]
pub const MAX_TOTAL_VERTICES: usize = 40_000;

/// Why a Lottie document was not handed to rlottie.
#[cfg(feature = "native-media")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LottieReject {
    /// Larger than [`MAX_LOTTIE_BYTES`].
    TooLarge,
    /// Not JSON, nested too deeply, or not a Lottie object.
    Malformed,
    /// A precomp refers (directly or through others) to itself, or nests too deeply.
    RefCycle,
    /// Dimensions, duration, layer count or expanded layer count out of bounds.
    TooComplex(&'static str),
    /// rlottie refused it.
    Engine,
}

/// Checks a Lottie document before rlottie sees it. rlottie (C++) aborts the whole process on a
/// self-referencing precomp and spends unbounded time on huge shapes; neither can be caught
/// in-process, so they are rejected here from the parsed JSON (BAD ACTOR 7.6 F-06):
///
/// * size <= [`MAX_LOTTIE_BYTES`] and JSON nesting within serde_json's recursion limit;
/// * `w`/`h` finite in `1..=4096`, `fr` finite and positive, `ip`/`op` finite, at most 1e6 frames;
/// * at most 5 000 vertices per bezier path and 40 000 in all (measured: 10 000 in one path 0.06 s, 20 000 > 100 s),
///   at most 1 000 star points;
/// * at most 20 000 layers in total, asset ids unique, `refId` references acyclic (checked from every
///   asset, reachable or not), nesting depth <= 64 (a deeper chain is reported as `RefCycle`), and at most
///   200 000 layer instances once precomps are expanded (a DAG that references the next precomp
///   twice per level would otherwise be exponential).
#[cfg(feature = "native-media")]
pub fn validate_lottie(data: &str) -> Result<(), LottieReject> {
    use serde_json::Value;
    if data.len() as u64 > MAX_LOTTIE_BYTES {
        return Err(LottieReject::TooLarge);
    }
    let v: Value = serde_json::from_str(data).map_err(|_| LottieReject::Malformed)?;
    let root = v.as_object().ok_or(LottieReject::Malformed)?;
    let num = |k: &str| root.get(k).and_then(Value::as_f64);
    let (w, h) = (num("w").ok_or(LottieReject::Malformed)?, num("h").ok_or(LottieReject::Malformed)?);
    if !(1.0..=4096.0).contains(&w) || !(1.0..=4096.0).contains(&h) {
        return Err(LottieReject::TooComplex("size"));
    }
    let fr = num("fr").ok_or(LottieReject::Malformed)?;
    let (ip, op) = (num("ip").ok_or(LottieReject::Malformed)?, num("op").ok_or(LottieReject::Malformed)?);
    if !(fr.is_finite() && fr > 0.0 && ip.is_finite() && op.is_finite()) || (op - ip).abs() > 1e6 {
        return Err(LottieReject::TooComplex("time"));
    }
    let layers_of = |val: &Value| -> Vec<Value> { val.get("layers").and_then(Value::as_array).cloned().unwrap_or_default() };
    // Path complexity: rlottie's rasteriser has a cliff (10k vertices in one path 0.06 s, 20k more
    // than 100 s). Bezier paths are objects with parallel `v`/`i`/`o` arrays; keyframed paths repeat
    // them per keyframe, so every one is counted.
    let (mut vertices, mut stack) = (0usize, vec![&v]);
    while let Some(node) = stack.pop() {
        match node {
            Value::Object(m) => {
                if let (Some(Value::Array(vs)), Some(_), Some(_)) = (m.get("v"), m.get("i"), m.get("o")) {
                    if vs.len() > MAX_PATH_VERTICES {
                        return Err(LottieReject::TooComplex("path vertices"));
                    }
                    vertices += vs.len();
                }
                if m.get("ty").and_then(Value::as_str) == Some("sr") {
                    let pt = m.get("pt").and_then(|p| p.get("k")).and_then(Value::as_f64);
                    if pt.is_some_and(|n| !(0.0..=1000.0).contains(&n)) {
                        return Err(LottieReject::TooComplex("star points"));
                    }
                }
                stack.extend(m.values());
            }
            Value::Array(a) => stack.extend(a.iter()),
            _ => {}
        }
        if vertices > MAX_TOTAL_VERTICES {
            return Err(LottieReject::TooComplex("path vertices"));
        }
    }
    // Graph: node 0 = the root composition, then one node per asset that has layers.
    let assets: Vec<&Value> = root.get("assets").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default();
    let mut ids: HashMap<String, usize> = HashMap::new();
    let mut nodes: Vec<Vec<Value>> = vec![layers_of(&v)];
    for a in &assets {
        if a.get("layers").is_some() {
            if let Some(id) = a.get("id").and_then(Value::as_str) {
                // Two assets with one id: which one a `refId` means is up to the engine, so the
                // graph checked here might not be the graph rlottie walks. Refuse the document.
                if ids.insert(id.to_string(), nodes.len()).is_some() {
                    return Err(LottieReject::Malformed);
                }
                nodes.push(layers_of(a));
            }
        }
    }
    let total: usize = nodes.iter().map(Vec::len).sum();
    if total > 20_000 {
        return Err(LottieReject::TooComplex("layers"));
    }
    // Edges: layer `refId` -> the asset composition it instantiates.
    let edges: Vec<Vec<usize>> = nodes
        .iter()
        .map(|ls| ls.iter().filter_map(|l| l.get("refId").and_then(Value::as_str).and_then(|r| ids.get(r).copied())).collect())
        .collect();
    // Iterative DFS from every node (a cycle among assets the root never reaches is refused too:
    // the engine might still resolve it): cycle detection and depth.
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        New,
        Open,
        Done,
    }
    let mut mark = vec![Mark::New; nodes.len()];
    for start in 0..nodes.len() {
        if mark[start] != Mark::New {
            continue;
        }
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        mark[start] = Mark::Open;
        while let Some(&(n, i)) = stack.last() {
            if stack.len() > 64 {
                return Err(LottieReject::RefCycle);
            }
            if let Some(&next) = edges[n].get(i) {
                stack.last_mut().unwrap().1 += 1;
                match mark[next] {
                    Mark::Open => return Err(LottieReject::RefCycle),
                    Mark::New => {
                        mark[next] = Mark::Open;
                        stack.push((next, 0));
                    }
                    Mark::Done => {}
                }
            } else {
                mark[n] = Mark::Done;
                stack.pop();
            }
        }
    }
    // Expanded layer instances (memoised, saturating): the graph is acyclic now.
    let mut memo: Vec<Option<u64>> = vec![None; nodes.len()];
    let mut order: Vec<usize> = Vec::new();
    let mut seen = vec![false; nodes.len()];
    let mut st = vec![(0usize, 0usize)];
    seen[0] = true;
    while let Some(&(n, i)) = st.last() {
        if let Some(&next) = edges[n].get(i) {
            st.last_mut().unwrap().1 += 1;
            if !seen[next] {
                seen[next] = true;
                st.push((next, 0));
            }
        } else {
            order.push(n);
            st.pop();
        }
    }
    for n in order {
        let mut count = nodes[n].len() as u64;
        for &e in &edges[n] {
            count = count.saturating_add(memo[e].unwrap_or(0));
        }
        memo[n] = Some(count);
    }
    if memo[0].unwrap_or(0) > 200_000 {
        return Err(LottieReject::TooComplex("expanded layers"));
    }
    Ok(())
}

/// Validates ([`validate_lottie`]) and parses a Lottie document.
#[cfg(feature = "native-media")]
pub fn parse_lottie_guarded(data: String) -> Result<rlottie::Animation, LottieReject> {
    validate_lottie(&data)?;
    rlottie::Animation::from_data(data, String::new(), String::new()).ok_or(LottieReject::Engine)
}

/// Parsed Lottie animations by path: a content-only cache (no session state, no hover/click),
/// parsed **outside** any lock that other sessions need, revalidated against the file's
/// `(len, mtime)` (a changed file is reloaded; a rejected file is not re-parsed on every frame).
#[cfg(feature = "native-media")]
pub struct LottieCache {
    entries: Mutex<HashMap<PathBuf, LottieEntry>>,
}

#[cfg(feature = "native-media")]
struct LottieEntry {
    stamp: (u64, Option<std::time::SystemTime>),
    anim: Option<Arc<Mutex<SafeAnimation>>>,
}

#[cfg(feature = "native-media")]
impl LottieCache {
    const MAX_ENTRIES: usize = 64;

    /// Returns the global singleton instance.
    pub fn get() -> &'static Self {
        static INSTANCE: OnceLock<LottieCache> = OnceLock::new();
        INSTANCE.get_or_init(|| Self { entries: Mutex::new(HashMap::new()) })
    }

    /// The animation of `path`, parsing it on a miss; `None` when missing or rejected (remembered).
    pub fn get_or_load(&self, path: &Path) -> Option<Arc<Mutex<SafeAnimation>>> {
        let meta = std::fs::metadata(path).ok();
        let stamp = meta.as_ref().map_or((0, None), |m| (m.len(), m.modified().ok()));
        {
            let lock = self.entries.lock().unwrap();
            if let Some(e) = lock.get(path) {
                if e.stamp == stamp {
                    return e.anim.clone();
                }
            }
        }
        // Parse without holding the cache lock.
        let anim = match meta {
            Some(m) if m.len() > MAX_LOTTIE_BYTES => {
                tracing::warn!("lottie {:?} refused: {:?}", path, LottieReject::TooLarge);
                None
            }
            _ => crate::render::renderer::Renderer::read_asset(path)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .and_then(|text| match parse_lottie_guarded(text) {
                    Ok(a) => Some(Arc::new(Mutex::new(SafeAnimation { anim: a }))),
                    Err(e) => {
                        tracing::warn!("lottie {:?} refused: {:?}", path, e);
                        None
                    }
                }),
        };
        let mut lock = self.entries.lock().unwrap();
        if lock.len() >= Self::MAX_ENTRIES && !lock.contains_key(path) {
            lock.clear();
        }
        lock.insert(path.to_path_buf(), LottieEntry { stamp, anim: anim.clone() });
        anim
    }
}

/// A cache for rendered graphic frames.
///
/// Implements a simple FIFO eviction strategy when the capacity limit of 100 is reached.
pub struct AssetCache {
    cache: Mutex<VecDeque<(CacheKey, CacheValue)>>,
}

impl AssetCache {
    const CAPACITY: usize = 100;

    /// Returns the global singleton instance of the cache.
    pub fn get() -> &'static Self {
        static INSTANCE: OnceLock<AssetCache> = OnceLock::new();
        INSTANCE.get_or_init(|| Self {
            cache: Mutex::new(VecDeque::new()),
        })
    }

    /// Looks up a cached graphic frame matching the key.
    pub fn lookup(&self, key: &CacheKey) -> Option<CacheValue> {
        let lock = self.cache.lock().unwrap();
        lock.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }

    /// Inserts a new graphic frame into the cache, evicting the oldest element if full.
    pub fn insert(&self, key: CacheKey, value: CacheValue) {
        let mut lock = self.cache.lock().unwrap();
        lock.retain(|(k, _)| k != &key);
        if lock.len() >= Self::CAPACITY {
            lock.pop_front();
        }
        lock.push_back((key, value));
    }
}

/// A cache for parsed resvg vector graphics Trees.
///
/// Implements a simple FIFO eviction strategy when the capacity limit of 20 is reached.
/// The one font SVG text may use (OFL, see assets/fonts/NotoSans-OFL.txt).
#[cfg(feature = "native-media")]
static SVG_SANS_TTF: &[u8] = include_bytes!("../../assets/fonts/NotoSans-Regular.ttf");

#[cfg(feature = "native-media")]
pub struct SvgCache {
    trees: Mutex<VecDeque<(PathBuf, Arc<resvg::usvg::Tree>)>>,
}

#[cfg(feature = "native-media")]
impl SvgCache {
    const CAPACITY: usize = 20;

    /// Returns the global singleton instance of the SVG cache.
    pub fn get() -> &'static Self {
        static INSTANCE: OnceLock<SvgCache> = OnceLock::new();
        INSTANCE.get_or_init(|| Self {
            trees: Mutex::new(VecDeque::new()),
        })
    }

    /// Retrieves an SVG tree if cached, otherwise reads the file, parses, and inserts it.
    pub fn get_or_load(&self, path: &Path) -> anyhow::Result<Arc<resvg::usvg::Tree>> {
        let mut lock = self.trees.lock().unwrap();
        if let Some((_, tree)) = lock.iter().find(|(p, _)| p == path) {
            return Ok(Arc::clone(tree));
        }

        let content = crate::render::renderer::Renderer::read_asset(path)?;
        
        // Text in SVG uses the bundled Noto Sans only, never the machine's fonts: the same page must
        // rasterise identically on every server and in CI (goldens), and a server should not read
        // arbitrary system font files on behalf of a page.
        let mut fontdb = resvg::usvg::fontdb::Database::new();
        fontdb.load_font_data(SVG_SANS_TTF.to_vec());
        fontdb.set_sans_serif_family("Noto Sans");
        fontdb.set_serif_family("Noto Sans");
        fontdb.set_monospace_family("Noto Sans");
        fontdb.set_cursive_family("Noto Sans");
        fontdb.set_fantasy_family("Noto Sans");

        let opt = resvg::usvg::Options {
            font_family: "Noto Sans".to_string(),
            fontdb: Arc::new(fontdb),
            ..Default::default()
        };
        
        let tree = resvg::usvg::Tree::from_data(&content, &opt)
            .map_err(|e| anyhow::anyhow!("SVG parse error: {:?}", e))?;
        
        let arc_tree = Arc::new(tree);
        if lock.len() >= Self::CAPACITY {
            lock.pop_front();
        }
        lock.push_back((path.to_path_buf(), Arc::clone(&arc_tree)));
        Ok(arc_tree)
    }
}

#[cfg(feature = "native-media")]
use std::process::{Child, Command, Stdio};
#[cfg(feature = "native-media")]
use std::io::Read;
#[cfg(feature = "native-media")]
use std::thread;
#[cfg(feature = "native-media")]
use std::time::Instant;

/// Active video streaming session pipe connecting to an FFmpeg background process.
#[cfg(feature = "native-media")]
pub struct VideoPlayer {
    /// Target frame output width in pixels.
    pub width: u32,
    /// Target frame output height in pixels.
    pub height: u32,
    /// Video playback speed frame-rate (frames per second).
    pub fps: u32,
    /// Thread-shared reference storing the last read raw RGBA frame buffer.
    pub frame_buffer: Arc<RwLock<Option<Arc<Vec<u8>>>>>,
    /// Monotonically incremented whenever a new RGBA frame is read from FFmpeg.
    pub frame_seq: Arc<AtomicU64>,
    /// Set by the reader thread when `ffmpeg` stdout reaches EOF/error.
    exited: Arc<std::sync::atomic::AtomicBool>,
    /// Active `StreamHub` leases holding this player open.
    leases: usize,
    /// Handle to the child FFmpeg process piping output bytes.
    pub child: Child,
    /// Timestamp of the last successful frame read access.
    pub last_accessed: Instant,
}

#[cfg(feature = "native-media")]
impl VideoPlayer {
    fn has_exited(&mut self) -> bool {
        if self.exited.load(Ordering::Acquire) {
            return true;
        }
        matches!(self.child.try_wait(), Ok(Some(_)))
    }
}

/// Result of polling a leased `StreamHub` video player.
#[cfg(feature = "native-media")]
#[derive(Debug, Clone)]
pub enum StreamPollState {
    /// A decoded RGBA frame is available with its monotonic sequence number.
    Frame(u64, Arc<Vec<u8>>),
    /// The child process is alive and still decoding its first frame.
    Pending,
    /// The child process exited or was removed (caller should not respawn in a tight loop).
    Exited,
}

#[cfg(feature = "native-media")]
impl Drop for VideoPlayer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Most `ffmpeg` video players running at once (one process and one reader thread each).
#[cfg(feature = "native-media")]
pub const MAX_VIDEO_PLAYERS: usize = 8;

/// Largest decoded video frame, in pixels (16 MiB of RGBA). Callers scale the target size
/// down to this with [`capped_video_dims`] before asking for frames.
#[cfg(feature = "native-media")]
pub const MAX_VIDEO_PIXELS: u64 = 4 * 1024 * 1024;

/// Container extensions handed to `ffmpeg`. Playlists (`.m3u8`), concat lists and anything
/// else that can make `ffmpeg` open further files or URLs are not on it.
#[cfg(feature = "native-media")]
pub const VIDEO_EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "webm", "mkv", "avi", "gif", "ogv"];

/// Demuxers `ffmpeg` may use for a page video (`-format_whitelist`): a file whose content is
/// really an HLS playlist or concat list is refused even under a video extension.
#[cfg(feature = "native-media")]
const VIDEO_DEMUXERS: &str = "mov,matroska,webm,avi,gif,ogg";

/// `(w, h)` scaled down, aspect kept, so `w * h <= MAX_VIDEO_PIXELS`; `None` for an empty size.
#[cfg(feature = "native-media")]
pub fn capped_video_dims(w: u32, h: u32) -> Option<(u32, u32)> {
    if w == 0 || h == 0 {
        return None;
    }
    let px = u64::from(w) * u64::from(h);
    if px <= MAX_VIDEO_PIXELS {
        return Some((w, h));
    }
    let f = (MAX_VIDEO_PIXELS as f64 / px as f64).sqrt();
    let (mut cw, mut ch) = (((f64::from(w) * f) as u32).max(1), ((f64::from(h) * f) as u32).max(1));
    // float rounding can leave the product a hair above the cap
    while u64::from(cw) * u64::from(ch) > MAX_VIDEO_PIXELS {
        if cw >= ch { cw -= 1 } else { ch -= 1 }
    }
    Some((cw, ch))
}

/// Bytes of one RGBA frame, `None` if the size is empty or above [`MAX_VIDEO_PIXELS`].
#[cfg(feature = "native-media")]
pub fn video_frame_bytes(w: u32, h: u32) -> Option<usize> {
    let px = u64::from(w).checked_mul(u64::from(h))?;
    if px == 0 || px > MAX_VIDEO_PIXELS {
        return None;
    }
    usize::try_from(px * 4).ok()
}

/// Validates that `path` has a safe video extension and contains no control characters,
/// parent traversal (`..`), leading `-` option prefix, or protocol separator (`:`).
#[cfg(feature = "native-media")]
fn is_safe_ffmpeg_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    if !VIDEO_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()) {
        return false;
    }
    if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return false;
    }
    #[cfg(unix)]
    let raw: &[u8] = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes()
    };
    #[cfg(not(unix))]
    let raw: &[u8] = match path.to_str() {
        Some(s) => s.as_bytes(),
        None => return false,
    };
    if raw.is_empty() || raw[0] == b'-' {
        return false;
    }
    if raw.iter().any(|&b| b < 0x20 || b == 0x7f) {
        return false;
    }
    #[cfg(unix)]
    if raw.contains(&b':') {
        return false;
    }
    #[cfg(not(unix))]
    {
        // Allow only a Windows drive letter `C:` at index 1.
        for (i, &b) in raw.iter().enumerate() {
            if b == b':' && !(i == 1 && raw[0].is_ascii_alphabetic()) {
                return false;
            }
        }
    }
    true
}

#[cfg(feature = "native-media")]
fn build_ffmpeg_args_with_input(input: std::ffi::OsString, width: u32, height: u32, fps: u32) -> Option<Vec<std::ffi::OsString>> {
    use std::ffi::OsString;
    video_frame_bytes(width, height)?;
    let fps = fps.clamp(1, 60);
    let mut args: Vec<OsString> = [
        "-nostdin", "-hide_banner", "-loglevel", "error",
        "-protocol_whitelist", "file",
        "-format_whitelist", VIDEO_DEMUXERS,
        "-stream_loop", "-1", // Loop input infinitely.
        "-i",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    args.push(input);
    for a in [
        "-r".to_string(), fps.to_string(),
        "-vf".to_string(), format!("scale={}:{}", width, height),
        "-f".to_string(), "image2pipe".to_string(),
        "-pix_fmt".to_string(), "rgba".to_string(),
        "-vcodec".to_string(), "rawvideo".to_string(),
        "-".to_string(),
    ] {
        args.push(OsString::from(a));
    }
    Some(args)
}

/// The `ffmpeg` command line for one looping page video, or `None` when the file may not be
/// played: wrong extension, hostile path (control chars, `..`, leading `-`, `:` protocol), or a
/// size outside [`video_frame_bytes`]. The input goes through the `file:` protocol only
/// (`-protocol_whitelist file`, so no network, and a name like `/app/-.mp4` is a file, not stdin),
/// through the container demuxers in [`VIDEO_DEMUXERS`] only, with stdin off.
#[cfg(feature = "native-media")]
pub fn ffmpeg_video_args(path: &Path, width: u32, height: u32, fps: u32) -> Option<Vec<std::ffi::OsString>> {
    if !is_safe_ffmpeg_path(path) {
        return None;
    }
    let mut input = std::ffi::OsString::from("file:");
    input.push(path.as_os_str());
    build_ffmpeg_args_with_input(input, width, height, fps)
}

/// Builds the `ffmpeg` command line reading from an already-opened inherited file descriptor
/// path (e.g. `"/proc/self/fd/0"` on Linux), closing the TOCTOU window between validation and
/// `ffmpeg` open and never placing untrusted filenames on the `ffmpeg` command line.
#[cfg(feature = "native-media")]
pub fn ffmpeg_video_args_fd(
    ext_path: &Path,
    fd_path: &str,
    width: u32,
    height: u32,
    fps: u32,
) -> Option<Vec<std::ffi::OsString>> {
    if !is_safe_ffmpeg_path(ext_path) {
        return None;
    }
    let mut input = std::ffi::OsString::from("file:");
    input.push(fd_path);
    build_ffmpeg_args_with_input(input, width, height, fps)
}

/// Encodes an RGBA8 pixel buffer (`width * height * 4` bytes) into a baseline JPEG byte vector.
/// Returns `None` if dimensions overflow [`video_frame_bytes`] or `rgba.len()` does not match.
#[cfg(feature = "native-media")]
pub fn encode_rgba_to_jpeg(rgba: &[u8], width: u32, height: u32, quality: u8) -> Option<Vec<u8>> {
    let expected = video_frame_bytes(width, height)?;
    if rgba.len() != expected {
        return None;
    }
    let mut rgb = Vec::with_capacity((expected / 4) * 3);
    for px in rgba.chunks_exact(4) {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(10, 95));
    enc.encode(&rgb, width, height, image::ExtendedColorType::Rgb8).ok()?;
    Some(out)
}

/// Registry managing active background FFmpeg subprocess streams.
#[cfg(feature = "native-media")]
pub struct VideoPlayerRegistry {
    players: Mutex<HashMap<(PathBuf, u32, u32, u32), VideoPlayer>>,
}

#[cfg(feature = "native-media")]
impl VideoPlayerRegistry {
    /// Returns the global singleton instance of the registry.
    pub fn get() -> &'static Self {
        static INSTANCE: OnceLock<VideoPlayerRegistry> = OnceLock::new();
        INSTANCE.get_or_init(|| Self {
            players: Mutex::new(HashMap::new()),
        })
    }

    /// Checks if the `ffmpeg` executable is installed and available in system environment path.
    pub fn is_ffmpeg_available() -> bool {
        static AVAILABLE: OnceLock<bool> = OnceLock::new();
        *AVAILABLE.get_or_init(|| {
            Command::new("ffmpeg")
                .arg("-version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok()
        })
    }

    /// Reads the current frame buffer from a video playback stream.
    ///
    /// Spawns a new FFmpeg process if no stream is currently active for this file configuration.
    /// Cleans up stale inactive streams.
    pub fn get_frame(&self, path: &Path, width: u32, height: u32, fps: u32) -> Option<Arc<Vec<u8>>> {
        self.get_frame_with_seq(path, width, height, fps).map(|(_, buf)| buf)
    }

    /// Like [`Self::get_frame`], also returning the monotonic frame sequence number from the
    /// FFmpeg reader thread so downstream encoders only re-encode when a new frame arrives.
    pub fn get_frame_with_seq(&self, path: &Path, width: u32, height: u32, fps: u32) -> Option<(u64, Arc<Vec<u8>>)> {
        let mut players = self.players.lock().unwrap();
        let now = Instant::now();

        // 1. Reap exited children (no zombies) and stale unleased players (inactivity > 5 seconds).
        players.retain(|_, player| {
            !player.has_exited()
                && (player.leases > 0
                    || now.duration_since(player.last_accessed) <= std::time::Duration::from_secs(5))
        });

        // 2. Lookup or create player (a bounded number of ffmpeg processes at once)
        let key = (path.to_path_buf(), width, height, fps);
        if !players.contains_key(&key) {
            if players.len() >= MAX_VIDEO_PLAYERS {
                tracing::warn!("video: {} players already running; {:?} not started", players.len(), path);
                return None;
            }
            if let Some(player) = Self::spawn_player(path, None, width, height, fps) {
                players.insert(key.clone(), player);
            } else {
                return None;
            }
        }

        if let Some(player) = players.get_mut(&key) {
            player.last_accessed = now;
            let buf = player.frame_buffer.read().unwrap().clone()?;
            let seq = player.frame_seq.load(Ordering::Acquire);
            Some((seq, buf))
        } else {
            None
        }
    }

    /// Acquires a refcounted stream lease on a player for `(path, width, height, fps)`.
    /// When `validated_file` is supplied on Linux, `ffmpeg` reads directly from that already-opened
    /// regular file descriptor (`/proc/self/fd/0`) with zero TOCTOU race.
    pub fn acquire_stream_player(
        &self,
        path: &Path,
        validated_file: Option<std::fs::File>,
        width: u32,
        height: u32,
        fps: u32,
    ) -> bool {
        let mut players = self.players.lock().unwrap();
        let now = Instant::now();
        players.retain(|_, player| {
            !player.has_exited()
                && (player.leases > 0
                    || now.duration_since(player.last_accessed) <= std::time::Duration::from_secs(5))
        });
        let key = (path.to_path_buf(), width, height, fps);
        if let Some(existing) = players.get_mut(&key) {
            existing.leases = existing.leases.saturating_add(1);
            existing.last_accessed = now;
            return true;
        }
        if players.len() >= MAX_VIDEO_PLAYERS {
            tracing::warn!("video: {} players already running; {:?} not started", players.len(), path);
            return false;
        }
        if let Some(mut player) = Self::spawn_player(path, validated_file, width, height, fps) {
            player.leases = 1;
            players.insert(key, player);
            true
        } else {
            false
        }
    }

    /// Polls a leased stream player without respawning if the child exited (prevents fork-bombing
    /// on corrupt files and reaps dead children immediately).
    pub fn poll_stream_player(&self, path: &Path, width: u32, height: u32, fps: u32) -> StreamPollState {
        let mut players = self.players.lock().unwrap();
        let key = (path.to_path_buf(), width, height, fps);
        let dead = players.get_mut(&key).is_some_and(VideoPlayer::has_exited);
        if dead {
            players.remove(&key);
            return StreamPollState::Exited;
        }
        let Some(player) = players.get_mut(&key) else {
            return StreamPollState::Exited;
        };
        player.last_accessed = Instant::now();
        let buf = player.frame_buffer.read().unwrap().clone();
        match buf {
            Some(buf) => StreamPollState::Frame(player.frame_seq.load(Ordering::Acquire), buf),
            None => StreamPollState::Pending,
        }
    }

    /// Releases a stream lease; kills and reaps the `ffmpeg` child immediately when the last
    /// lease drops so window resizes never leave orphan children occupying `MAX_VIDEO_PLAYERS`.
    pub fn release_stream_player(&self, path: &Path, width: u32, height: u32, fps: u32) {
        let mut players = self.players.lock().unwrap();
        let key = (path.to_path_buf(), width, height, fps);
        let remove = if let Some(player) = players.get_mut(&key) {
            player.leases = player.leases.saturating_sub(1);
            player.leases == 0 || player.has_exited()
        } else {
            false
        };
        if remove {
            players.remove(&key);
        }
    }

    /// Reaps any exited or stale players and returns the number of currently running players.
    pub fn active_player_count(&self) -> usize {
        let mut players = self.players.lock().unwrap();
        let now = Instant::now();
        players.retain(|_, player| {
            !player.has_exited()
                && (player.leases > 0
                    || now.duration_since(player.last_accessed) <= std::time::Duration::from_secs(5))
        });
        players.len()
    }

    fn spawn_player(
        path: &Path,
        validated_file: Option<std::fs::File>,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Option<VideoPlayer> {
        let frame_size = video_frame_bytes(width, height)?;
        let (args, stdin_cfg) = {
            #[cfg(target_os = "linux")]
            {
                if let Some(file) = validated_file {
                    let args = ffmpeg_video_args_fd(path, "/proc/self/fd/0", width, height, fps)?;
                    (args, Stdio::from(file))
                } else {
                    let args = ffmpeg_video_args(path, width, height, fps)?;
                    (args, Stdio::null())
                }
            }
            #[cfg(not(target_os = "linux"))]
            {
                let _ = validated_file;
                let args = ffmpeg_video_args(path, width, height, fps)?;
                (args, Stdio::null())
            }
        };
        let child = Command::new("ffmpeg")
            .args(&args)
            .stdin(stdin_cfg)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();

        match child {
            Ok(mut child) => {
                let mut stdout = child.stdout.take()?;
                let frame_buffer: Arc<RwLock<Option<Arc<Vec<u8>>>>> = Arc::new(RwLock::new(None));
                let frame_buffer_clone = Arc::clone(&frame_buffer);
                let frame_seq = Arc::new(AtomicU64::new(0));
                let frame_seq_clone = Arc::clone(&frame_seq);
                let exited = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let exited_clone = Arc::clone(&exited);

                thread::spawn(move || {
                    loop {
                        let mut buf = vec![0u8; frame_size];
                        if stdout.read_exact(&mut buf).is_err() {
                            break;
                        }
                        *frame_buffer_clone.write().unwrap() = Some(Arc::new(buf));
                        frame_seq_clone.fetch_add(1, Ordering::Release);
                    }
                    exited_clone.store(true, Ordering::Release);
                });

                Some(VideoPlayer {
                    width,
                    height,
                    fps,
                    frame_buffer,
                    frame_seq,
                    exited,
                    leases: 0,
                    child,
                    last_accessed: Instant::now(),
                })
            }
            Err(e) => {
                tracing::warn!("Failed to spawn ffmpeg for video {:?}: {:?}", path, e);
                None
            }
        }
    }

    /// Kills and cleans up all active video streaming sub-processes.
    pub fn cleanup(&self) {
        let mut players = self.players.lock().unwrap();
        players.clear();
    }
}

/// Security review 2026-12-04 (NEON-07): what `ffmpeg` is allowed to open and how large a
/// frame may be.
#[cfg(all(test, feature = "native-media"))]
mod video_guard_tests {
    use super::*;

    fn joined(a: &[std::ffi::OsString]) -> Vec<String> {
        a.iter().map(|s| s.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn ffmpeg_reads_only_local_files_through_container_demuxers() {
        let a = joined(&ffmpeg_video_args(Path::new("/app/clip.mp4"), 640, 480, 10).unwrap());
        let i = a.iter().position(|x| x == "-i").unwrap();
        assert_eq!(a[i + 1], "file:/app/clip.mp4");
        let pw = a.iter().position(|x| x == "-protocol_whitelist").unwrap();
        assert!(pw < i && a[pw + 1] == "file");
        let fw = a.iter().position(|x| x == "-format_whitelist").unwrap();
        assert!(fw < i && !a[fw + 1].contains("hls") && !a[fw + 1].contains("concat"));
        assert!(a.contains(&"-nostdin".to_string()));
        // a file literally named "-" is still a file
        assert_eq!(joined(&ffmpeg_video_args(Path::new("/app/-.mp4"), 8, 8, 2).unwrap())[i + 1], "file:/app/-.mp4");
        for bad in ["/app/list.m3u8", "/app/x.txt", "/app/x.ffconcat", "/app/noext", "/app/x.sdp"] {
            assert!(ffmpeg_video_args(Path::new(bad), 8, 8, 2).is_none(), "{bad}");
        }
    }

    #[test]
    fn frame_sizes_are_capped_without_overflow() {
        assert_eq!(video_frame_bytes(655_350, 1_310_700), None, "used to overflow u32");
        assert_eq!(video_frame_bytes(0, 10), None);
        assert_eq!(video_frame_bytes(100, 50), Some(20_000));
        assert!(ffmpeg_video_args(Path::new("/a/b.mp4"), 65_535 * 10, 65_535 * 20, 30).is_none());
        let (w, h) = capped_video_dims(5000, 4000).unwrap();
        assert!(u64::from(w) * u64::from(h) <= MAX_VIDEO_PIXELS && w > 0 && h > 0);
        assert!((f64::from(w) / f64::from(h) - 1.25).abs() < 0.01, "aspect kept: {w}x{h}");
        let (w, h) = capped_video_dims(655_350, 1_310_700).unwrap();
        assert!(video_frame_bytes(w, h).is_some());
        assert_eq!(capped_video_dims(800, 600), Some((800, 600)));
        assert_eq!(capped_video_dims(0, 600), None);
    }

    #[test]
    fn jpeg_encoder_round_trips_and_rejects_bad_buffers() {
        let mut rgba = vec![0u8; 16 * 16 * 4];
        for (i, px) in rgba.chunks_exact_mut(4).enumerate() {
            px[0] = ((i * 7) & 0xff) as u8;
            px[1] = ((i * 13) & 0xff) as u8;
            px[2] = 200;
            px[3] = 255;
        }
        let jpeg = encode_rgba_to_jpeg(&rgba, 16, 16, 80).expect("jpeg bytes");
        assert!(jpeg.starts_with(&[0xFF, 0xD8]) && jpeg.ends_with(&[0xFF, 0xD9]));
        let decoded = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap();
        assert_eq!(decoded.width(), 16);
        assert_eq!(decoded.height(), 16);
        assert!(encode_rgba_to_jpeg(&rgba[..12], 16, 16, 80).is_none());
        assert!(encode_rgba_to_jpeg(&rgba, 0, 16, 80).is_none());
    }

    #[test]
    fn ba_us1_11_ffmpeg_video_args_rejects_flags_protocols_traversal_and_newlines() {
        for bad in [
            "-i.mp4",
            "-re.mp4",
            "-.mp4",
            "concat:a.mp4|b.mp4",
            "http://evil.example/video.mp4",
            "https://evil.example/video.mp4",
            "file:/etc/passwd.mp4",
            "pipe:0.mp4",
            "/app/../etc/secret.mp4",
            "/app/evil\n.mp4",
            "/app/evil\r\n.mp4",
            "/app/evil\x07.mp4",
            "/app/sub:clip.mp4",
        ] {
            assert!(
                ffmpeg_video_args(Path::new(bad), 64, 64, 15).is_none(),
                "ffmpeg_video_args must reject hostile path {bad:?}"
            );
            assert!(
                ffmpeg_video_args_fd(Path::new(bad), "/proc/self/fd/0", 64, 64, 15).is_none(),
                "ffmpeg_video_args_fd must reject hostile ext path {bad:?}"
            );
        }
        let fd_args = joined(&ffmpeg_video_args_fd(Path::new("/app/clip.mp4"), "/proc/self/fd/0", 64, 64, 15).unwrap());
        let i = fd_args.iter().position(|x| x == "-i").unwrap();
        assert_eq!(fd_args[i + 1], "file:/proc/self/fd/0");
    }
}

#[cfg(all(test, feature = "native-media"))]
mod lottie_guard_tests {
    use super::*;

    fn doc(assets: &str, layers: &str) -> String {
        format!(r#"{{"v":"5.5.2","fr":30,"ip":0,"op":60,"w":100,"h":100,"assets":[{assets}],"layers":[{layers}]}}"#)
    }
    const REF_A: &str = r#"{"ty":0,"refId":"a","ind":1}"#;

    #[test]
    fn plain_documents_pass() {
        assert_eq!(validate_lottie(&doc("", "")), Ok(()));
        assert_eq!(validate_lottie(&doc(r#"{"id":"a","layers":[{"ty":4}]}"#, REF_A)), Ok(()));
    }

    #[test]
    fn precomp_cycles_are_rejected() {
        let selfref = r#"{"id":"a","layers":[{"ty":0,"refId":"a"}]}"#;
        assert_eq!(validate_lottie(&doc(selfref, REF_A)), Err(LottieReject::RefCycle));
        let two = r#"{"id":"a","layers":[{"ty":0,"refId":"b"}]},{"id":"b","layers":[{"ty":0,"refId":"a"}]}"#;
        assert_eq!(validate_lottie(&doc(two, REF_A)), Err(LottieReject::RefCycle));
    }

    #[test]
    fn unreachable_cycles_and_duplicate_ids_are_rejected() {
        let lone = r#"{"id":"z","layers":[{"ty":0,"refId":"z"}]}"#;
        assert_eq!(validate_lottie(&doc(lone, "")), Err(LottieReject::RefCycle), "a cycle the root never reaches");
        let dup = r#"{"id":"a","layers":[{"ty":0,"refId":"a"}]},{"id":"a","layers":[]}"#;
        assert_eq!(validate_lottie(&doc(dup, REF_A)), Err(LottieReject::Malformed), "duplicate asset id");
        // a 3000-deep chain is refused by the depth cap (reported as RefCycle)
        let chain: Vec<String> = (0..3000).map(|i| format!(r#"{{"id":"c{i}","layers":[{{"refId":"c{n}"}}]}}"#, n = i + 1)).collect();
        assert_eq!(validate_lottie(&doc(&chain.join(","), r#"{"refId":"c0"}"#)), Err(LottieReject::RefCycle));
    }

    #[test]
    fn exponential_and_oversized_documents_are_rejected() {
        let assets: Vec<String> = (0..30).map(|i| format!(r#"{{"id":"c{i}","layers":[{{"refId":"c{n}"}},{{"refId":"c{n}"}}]}}"#, n = i + 1)).chain([r#"{"id":"c30","layers":[{"ty":4}]}"#.to_string()]).collect();
        // 30 levels would also be deeper than the 64-level cap only at 65+: this one is the instance count.
        assert!(matches!(validate_lottie(&doc(&assets.join(","), r#"{"refId":"c0"}"#)), Err(LottieReject::TooComplex(_))));
        assert_eq!(validate_lottie(&"[".repeat(100_000)), Err(LottieReject::Malformed));
        assert_eq!(validate_lottie(&" ".repeat(MAX_LOTTIE_BYTES as usize + 1)), Err(LottieReject::TooLarge));
        assert!(matches!(validate_lottie(r#"{"fr":30,"ip":0,"op":60,"w":2000000000,"h":10,"layers":[]}"#), Err(LottieReject::TooComplex("size"))));
        let pts = vec!["[1,1]"; MAX_PATH_VERTICES + 1].join(",");
        let big = doc("", &format!(r#"{{"shapes":[{{"ks":{{"k":{{"v":[{pts}],"i":[],"o":[]}}}}}}]}}"#));
        assert!(matches!(validate_lottie(&big), Err(LottieReject::TooComplex("path vertices"))));
    }
}
