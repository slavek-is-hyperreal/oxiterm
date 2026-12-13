//! Styling definitions and terminal capability profiling.
//!
//! This module represents ANSI colors, flexbox layout styles, and the Device
//! Attributes (DA1) response parser used for client terminal capability detection.

use serde::{Deserialize, Serialize};

/// Color representation in ANSI format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AnsiColor {
    /// Full 24-bit RGB color (TrueColor).
    TrueColor(u8, u8, u8),
    /// An index from the 256-color ANSI palette.
    Color256(u8),
    /// Reset the color to the terminal's default color.
    #[default]
    Reset,
}

/// Positioning mode for an element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Position {
    /// Standard flexbox flow layout (default).
    #[default]
    Static,
    /// Positioned relative to its normal position in flex flow.
    Relative,
    /// Removed from flex flow, positioned relative to nearest positioned ancestor.
    Absolute,
    /// Positioned relative to viewport root.
    Fixed,
}

/// `overflow-y`: what a box does with content taller than itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum OverflowY {
    /// The content paints past the box (the page scrolls). Default.
    #[default]
    Visible,
    /// The content is clipped to the box; there is no scroll.
    Hidden,
    /// The box clips its content, scrolls it (wheel, touch, keys) and shows a scrollbar.
    Scroll,
    /// Like `Scroll` (the scrollbar column is always reserved so layout never reflows); the
    /// scrollbar itself is drawn only while the content overflows.
    Auto,
}

impl OverflowY {
    /// Whether the box clips its content to its own rectangle.
    pub fn clips(self) -> bool {
        !matches!(self, OverflowY::Visible)
    }
    /// Whether the box can be scrolled by the user.
    pub fn scrolls(self) -> bool {
        matches!(self, OverflowY::Scroll | OverflowY::Auto)
    }
}

/// `scroll-anchor`: where a scrolling box keeps its view when content grows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ScrollAnchor {
    /// Keep the offset (default).
    #[default]
    Auto,
    /// Stay at the bottom while the view is at the bottom; do not move if the user scrolled up.
    End,
}

/// How the layout result is consumed: snapped to terminal cells or kept fractional.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RenderMode {
    /// Terminal cells: every length is rounded to whole cells (the only place snapping happens).
    #[default]
    Tui,
    /// Graphical output: lengths and rectangles stay fractional.
    Gui,
}

/// The computed styling of a node after resolving the TCSS cascade.
///
/// Maps flexbox positioning and visual attributes for DOM rendering.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ComputedStyle {
    /// Foreground text color.
    pub fg: AnsiColor,
    /// Background color.
    pub bg: AnsiColor,
    /// Element width in cell units (fractional in GUI mode).
    pub width: Option<f32>,
    /// Element height in cell units (fractional in GUI mode).
    pub height: Option<f32>,
    /// Flexbox layout direction (row or column).
    pub flex_direction: FlexDirection,
    /// Align items along the cross axis of the flex container.
    pub align_items: AlignItems,
    /// Distribute space between and around items along the main axis.
    pub justify_content: JustifyContent,
    /// Inner padding spaces.
    pub padding: Rect,
    /// Outer margin spaces.
    pub margin: Rect,
    /// Element border styling (if defined).
    pub border: Option<BorderStyle>,
    /// Optional flex shorthand value (flex-grow factor).
    pub flex: Option<f32>,
    /// Wrap mode for text content.
    pub wrap: WrapMode,
    /// Positioning model.
    pub position: Position,
    /// Top offset inset in character cells.
    pub top: Option<f32>,
    /// Right offset inset in character cells.
    pub right: Option<f32>,
    /// Bottom offset inset in character cells.
    pub bottom: Option<f32>,
    /// Left offset inset in character cells.
    pub left: Option<f32>,
    /// Stacking order layer priority.
    pub z_index: Option<i32>,
    /// Vertical overflow behaviour (`overflow-y`).
    #[serde(default)]
    pub overflow_y: OverflowY,
    /// Bottom anchoring of a scrolling box (`scroll-anchor`).
    #[serde(default)]
    pub scroll_anchor: ScrollAnchor,
    /// Active CSS transition declarations.
    pub transitions: Vec<TransitionSpec>,
    /// Optional opacity factor [0.0, 1.0].
    pub opacity: Option<f32>,
    /// Corner radius in cell units (horizontal axis), GUI renderers only. `None` = square.
    #[serde(default)]
    pub border_radius: Option<f32>,
    /// Font properties as declared (before inheritance). See [`FontDecl`].
    #[serde(default)]
    pub font: FontDecl,
}

/// A face of the font bundle (Phase 6). Only these two exist; see `docs/history/oxi-ui-plan-history.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum FontFace {
    /// `oxi-mono` (Noto Sans Mono): the default, one cell per column.
    #[default]
    Mono,
    /// `oxi-sans` (Noto Sans): proportional.
    Sans,
}

/// A declared `font-size`, kept relative until the inheritance pass.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum FontSize {
    /// An absolute size in px (`px`, `dp`, `ch` and `lh` are converted at parse time).
    Px(f32),
    /// A factor of the inherited size (`em`, `%`).
    Em(f32),
}

/// A declared `line-height`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum LineHeight {
    /// A factor of the node's own font size (unitless number, `em`, `%`, `normal` = 1.25).
    Multiplier(f32),
    /// An absolute height in px.
    Px(f32),
}

/// A declared `font-weight`. `Bolder`/`Lighter` are relative to the inherited weight.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum FontWeight {
    /// 1 to 1000 (`normal` = 400, `bold` = 700). 600 and above counts as bold.
    Absolute(u16),
    /// One step bolder than the inherited weight (CSS table).
    Bolder,
    /// One step lighter than the inherited weight (CSS table).
    Lighter,
}

/// The font properties a node declares itself. `None` means "inherit".
///
/// `family`, `size` and `line_height` are GUI only; `weight` and `italic` also reach the TUI
/// (bold/italic cell modifiers).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct FontDecl {
    /// `font-family`: first name in the list that maps to a bundle face.
    pub family: Option<FontFace>,
    /// `font-size`.
    pub size: Option<FontSize>,
    /// `line-height`.
    pub line_height: Option<LineHeight>,
    /// `font-weight`.
    pub weight: Option<FontWeight>,
    /// `font-style`: `true` for `italic`/`oblique`.
    pub italic: Option<bool>,
}

impl FontDecl {
    /// `true` when the node declares no font property at all.
    pub fn is_empty(&self) -> bool {
        self.family.is_none()
            && self.size.is_none()
            && self.line_height.is_none()
            && self.weight.is_none()
            && self.italic.is_none()
    }
}

/// Animatable CSS style property for transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AnimatableProperty {
    All,
    Left,
    Top,
    Right,
    Bottom,
    Width,
    Height,
    MarginLeft,
    MarginTop,
    MarginRight,
    MarginBottom,
    Opacity,
    Fg,
    Bg,
}

/// Transition timing and curve function.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub enum Easing {
    /// Constant rate of change.
    Linear,
    /// Standard CSS ease: cubic-bezier(0.25, 0.1, 0.25, 1.0).
    #[default]
    Ease,
    /// Slow start: cubic-bezier(0.42, 0.0, 1.0, 1.0).
    EaseIn,
    /// Fast start, smooth deceleration: cubic-bezier(0.0, 0.0, 0.58, 1.0).
    EaseOut,
    /// Slow start and slow end: cubic-bezier(0.42, 0.0, 0.58, 1.0).
    EaseInOut,
    /// Custom cubic Bézier curve defined by control points (x1, y1, x2, y2).
    CubicBezier(f32, f32, f32, f32),
    /// Damped harmonic oscillator spring physics (stiffness, damping, mass).
    Spring { stiffness: f32, damping: f32, mass: f32 },
}

/// Specification for animating a property on state change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransitionSpec {
    /// The style property to animate.
    pub property: AnimatableProperty,
    /// Duration of the transition in milliseconds.
    pub duration_ms: u32,
    /// Delay before transition starts in milliseconds.
    pub delay_ms: u32,
    /// Easing curve or physics function.
    pub easing: Easing,
}

/// Wrap mode for text rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum WrapMode {
    /// Do not wrap text.
    #[default]
    None,
    /// Wrap text at word boundaries.
    Word,
}

/// The direction of the flex container's layout.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
pub enum FlexDirection {
    /// Horizontal layout (default).
    #[default]
    Row,
    /// Vertical layout.
    Column,
}

/// Wyrównanie (alignment) of items along the cross axis.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
pub enum AlignItems {
    /// Align items to the start of the cross axis.
    FlexStart,
    /// Align items to the end of the cross axis.
    FlexEnd,
    /// Center items along the cross axis.
    Center,
    /// Stretch items to fill the container (default).
    #[default]
    Stretch,
}

/// Space distribution along the main axis of a flex container.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
pub enum JustifyContent {
    /// Align items to the start of the main axis (default).
    #[default]
    FlexStart,
    /// Align items to the end of the main axis.
    FlexEnd,
    /// Center items along the main axis.
    Center,
    /// Distribute items evenly; first item is at the start, last is at the end.
    SpaceBetween,
    /// Distribute items evenly with equal space around them.
    SpaceAround,
}

/// Margin or padding spacing metrics.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq)]
pub struct Rect {
    /// Top margin/padding size (cell units).
    pub top: f32,
    /// Right margin/padding size (cell units).
    pub right: f32,
    /// Bottom margin/padding size (cell units).
    pub bottom: f32,
    /// Left margin/padding size (cell units).
    pub left: f32,
}

/// Border styling definition containing colors and characters.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BorderStyle {
    /// Border color.
    pub fg: AnsiColor,
    /// Unicode character set used to draw borders.
    pub chars: BorderChars,
}

/// Unicode characters used to draw container borders.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BorderChars {
    /// Top-left corner character.
    pub top_left: char,
    /// Top border line character.
    pub top: char,
    /// Top-right corner character.
    pub top_right: char,
    /// Left border line character.
    pub left: char,
    /// Right border line character.
    pub right: char,
    /// Bottom-left corner character.
    pub bot_left: char,
    /// Bottom border line character.
    pub bot: char,
    /// Bottom-right corner character.
    pub bot_right: char,
}

impl BorderChars {
    /// Creates a classic single-line border character set with sharp corners.
    pub fn single() -> Self {
        Self {
            top_left: '┌',
            top: '─',
            top_right: '┐',
            left: '│',
            right: '│',
            bot_left: '└',
            bot: '─',
            bot_right: '┘',
        }
    }

    /// Creates a single-line border character set with rounded corners.
    pub fn rounded() -> Self {
        Self {
            top_left: '╭',
            top: '─',
            top_right: '╮',
            left: '│',
            right: '│',
            bot_left: '╰',
            bot: '─',
            bot_right: '╯',
        }
    }

    /// Creates a double-line border character set with sharp corners.
    pub fn double() -> Self {
        Self {
            top_left: '╔',
            top: '═',
            top_right: '╗',
            left: '║',
            right: '║',
            bot_left: '╚',
            bot: '═',
            bot_right: '╝',
        }
    }
}

impl Default for BorderChars {
    fn default() -> Self {
        Self::single()
    }
}

/// Supported color depth capabilities of the client terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ColorDepth {
    /// Full 24-bit TrueColor support.
    #[default]
    TrueColor,
    /// 256-color ANSI support (8-bit palette).
    Color256,
    /// Basic 16-color ANSI support.
    Color16,
    /// Monochrome / attribute-only display (VT100/VT52).
    Monochrome,
}

/// Graceful degradation tier for OxiUI archaic terminal mode (`A0`..`A5`).
///
/// Ordered from modern (`A0`) to most constrained (`A5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
pub enum ArchaicLevel {
    /// Modern terminal: 24-bit TrueColor, full Unicode, Kitty/Sixel/half-block images,
    /// full SGR (`bold`/`underline`/`italic`), SGR mouse, BSU/ESU.
    #[default]
    A0,
    /// 256-color terminal (`xterm-256color`, `screen-256color`): quantized 256-color palette,
    /// half-block images quantized to 256 colors, full Unicode.
    A1,
    /// 16-color terminal (`linux`, `ansi`, `cons25`, `xterm`): 16-color ANSI SGR (`30..37`/`90..97`),
    /// CP437/Latin-1 box drawing, width-preserving ASCII fallback for emoji/wide glyphs.
    A2,
    /// VT100-class monochrome terminal (`vt100`, `vt102`, `vt220`): attributes (`bold`/`underline`/
    /// `reverse`/`blink`), DEC Special Graphics line drawing (`ESC ( 0` / `ESC ( B`), ASCII
    /// luminance ramp images (` .:-=+*#%@`), mouse-less static layout.
    A3,
    /// VT52-class minimal terminal (`vt52`, `dumb`): plain 7-bit ASCII (`+-|`), no SGR attributes,
    /// plain cursor addressing, ASCII luminance ramp images, mouse-less static layout.
    A4,
    /// Dumb terminal / teletype (`dumb`, `tty33`, unknown TERM): no cursor addressing and no
    /// escape sequences at all; the page is printed as plain text and every interactive element
    /// is a numbered choice answered with a line (`3` + Enter).
    A5,
}

impl ArchaicLevel {
    /// Canonical uppercase label (`"A0"`..`"A4"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A0 => "A0",
            Self::A1 => "A1",
            Self::A2 => "A2",
            Self::A3 => "A3",
            Self::A4 => "A4",
            Self::A5 => "A5",
        }
    }

    /// Corresponding [`ColorDepth`] for this archaic level.
    pub const fn color_depth(self) -> ColorDepth {
        match self {
            Self::A0 => ColorDepth::TrueColor,
            Self::A1 => ColorDepth::Color256,
            Self::A2 => ColorDepth::Color16,
            Self::A3 | Self::A4 | Self::A5 => ColorDepth::Monochrome,
        }
    }

    /// Returns `true` when mouse tracking and pointer drag interactions are permitted (`A0`..`A2`).
    pub const fn allows_mouse(self) -> bool {
        matches!(self, Self::A0 | Self::A1 | Self::A2)
    }

    /// Returns `true` when Kitty/Sixel pixel graphics protocols are permitted (`A0` only).
    pub const fn allows_graphics(self) -> bool {
        matches!(self, Self::A0)
    }

    /// Returns `true` when synchronized output (`?2026h`/`?2026l`) should be emitted (`A0`..`A1`).
    pub const fn allows_bsu_esu(self) -> bool {
        matches!(self, Self::A0 | Self::A1)
    }

    /// Returns `true` when alternate screen buffer (`?1049h`/`?1049l`) is used (`A0`..`A2`).
    pub const fn allows_alt_screen(self) -> bool {
        matches!(self, Self::A0 | Self::A1 | Self::A2)
    }

    /// Returns `true` when the level is line-oriented (`A5`): no cursor addressing and no escape
    /// sequences; the page is printed top-down and driven by numbered choices.
    pub const fn is_line_oriented(self) -> bool {
        matches!(self, Self::A5)
    }
}

impl std::fmt::Display for ArchaicLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for ArchaicLevel {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_uppercase().as_str() {
            "A0" => Ok(Self::A0),
            "A1" => Ok(Self::A1),
            "A2" => Ok(Self::A2),
            "A3" => Ok(Self::A3),
            "A4" => Ok(Self::A4),
            "A5" => Ok(Self::A5),
            other => Err(format!("invalid archaic level '{other}', expected A0..A5")),
        }
    }
}

/// Server-side archaic mode policy (O-25: operator decides, client may only ask).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ArchaicPolicy {
    /// Detect from client hints (`TERM`, `COLORTERM`, DA1 replies).
    #[default]
    Auto,
    /// Force an exact [`ArchaicLevel`]; client hints and DA1 replies cannot override it.
    Forced(ArchaicLevel),
}

impl std::fmt::Display for ArchaicPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Forced(lvl) => f.write_str(lvl.as_str()),
        }
    }
}

impl std::str::FromStr for ArchaicPolicy {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if trimmed.eq_ignore_ascii_case("auto") {
            return Ok(Self::Auto);
        }
        ArchaicLevel::from_str(trimmed)
            .map(Self::Forced)
            .map_err(|_| format!("invalid archaic policy '{trimmed}', expected A0..A5 or auto"))
    }
}

fn sanitize_env_token(val: &str) -> String {
    // Printable ASCII only: the value ends up in logs and admin views, so bidi overrides,
    // zero-width characters and look-alikes are dropped, not kept.
    val.chars()
        .filter(|c| (' '..='~').contains(c))
        .take(64)
        .collect()
}

fn da1_primary_code(s: &str) -> Option<&str> {
    let start = s.find("\x1b[?")?;
    let rest = &s[start + 3..];
    let end = rest.find('c')?;
    rest[..end].split(';').next().filter(|part| !part.is_empty())
}

/// Capabilities profile of the connected client terminal.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TerminalProfile {
    /// Most constrained level a device reply has put this session at (`auto` policy only).
    #[serde(default)]
    pub reply_floor: Option<ArchaicLevel>,
    /// True if the terminal supports the Kitty keyboard protocol for extended keys.
    pub supports_kitty_kbd: bool,
    /// True if the terminal supports direct graphics rendering via Kitty Graphics Protocol.
    pub supports_kitty_gfx: bool,
    /// True if the terminal supports image rendering via Sixel.
    pub supports_sixel: bool,
    /// True if the terminal supports extended SGR mouse tracking (1006).
    pub supports_sgr_mouse: bool,
    /// Detected color depth support.
    pub color_depth: ColorDepth,
    /// Resolved archaic rendering tier (`A0`..`A5`).
    #[serde(default)]
    pub archaic_level: ArchaicLevel,
    /// Server-side archaic policy (`Auto` or `Forced(level)`, O-25).
    #[serde(default)]
    pub archaic_policy: ArchaicPolicy,
    /// Sanitized client `TERM` hint, if reported.
    #[serde(default)]
    pub term_name: Option<String>,
    /// Sanitized client `COLORTERM` hint, if reported.
    #[serde(default)]
    pub colorterm: Option<String>,
    /// True if the client is a web client using DOM media overlays.
    #[serde(default)]
    pub is_web: bool,
    /// Who owns interactive media state (the Rive toggle's hover/click/toggled bits, Lottie
    /// pacing): the session id, set by the event loop per frame. Never on the wire. Sessions with
    /// different scopes do not see each other's state (BAD ACTOR 7.6 F-12).
    #[serde(skip)]
    pub playback_scope: u64,
    /// The client plays `.riv` files itself in a DOM overlay (a display-list client with the
    /// vendored Rive runtime, U.Rive): the cell renderer draws nothing for a playable `.riv`.
    /// Set by the event loop per frame, never on the wire.
    #[serde(skip)]
    pub rive_overlay: bool,
    /// Set when a web client cannot negotiate the video stream codec (e.g. `STREAM_CAPS` omitted
    /// `image/jpeg` or archaic level forbids video): `<video>` renders its text fallback instead
    /// of leaving an empty slot. Never on the wire.
    #[serde(skip)]
    pub stream_video_fallback: bool,
}

impl TerminalProfile {
    /// Detects an [`ArchaicLevel`] from `TERM` and `COLORTERM` client hints.
    pub fn detect_archaic_level(term: Option<&str>, colorterm: Option<&str>) -> ArchaicLevel {
        let ct = colorterm.map_or_default(|v| sanitize_env_token(v).to_ascii_lowercase());
        let ct_truecolor = ct == "truecolor" || ct == "24bit";
        let ct_256 = ct == "256color" || ct == "8bit";

        // No `TERM` hint at all (no pty-req, web, tests): keep the modern default.
        let Some(raw_term) = term else {
            return ArchaicLevel::A0;
        };
        let t = sanitize_env_token(raw_term).to_ascii_lowercase();

        // A5: dumb terminals and teletypes, and a client that sent an empty `TERM` (it declares
        // no capability at all): nothing but plain lines can be assumed.
        if t.is_empty()
            || t == "dumb"
            || t == "unknown"
            || t == "network"
            || t == "lpr"
            || t == "teletype"
            || t == "tty"
            || (t.starts_with("tty") && t[3..].chars().all(|c| c.is_ascii_digit()) && t.len() > 3)
        {
            return ArchaicLevel::A5;
        }

        // A4: VT52-class terminals.
        if t == "vt52" || t.starts_with("vt52-") {
            return ArchaicLevel::A4;
        }

        // A3: DEC VT100/VT102/VT220 monochrome attribute terminals.
        if t == "vt100"
            || t.starts_with("vt100-")
            || t == "vt101"
            || t == "vt102"
            || t.starts_with("vt102-")
            || t == "vt220"
            || t.starts_with("vt220-")
            || t == "vt240"
            || t == "vt320"
            || t == "vt340"
            || t == "vt420"
            || t == "vt520"
        {
            return ArchaicLevel::A3;
        }

        // A2: 16-color console/BBS/classic ANSI/plain xterm terminals.
        if t == "linux"
            || t.starts_with("linux-")
            || t == "ansi"
            || t.starts_with("ansi-")
            || t == "cons25"
            || t.starts_with("cons25")
            || t == "pcansi"
            || t == "scoansi"
            || t == "cygwin"
            || t == "rxvt"
            || t == "putty"
            || t == "xterm-16color"
            || t == "xterm-color"
        {
            return ArchaicLevel::A2;
        }

        if t == "xterm" || t == "screen" || t == "tmux" {
            return if ct_truecolor {
                ArchaicLevel::A0
            } else if ct_256 {
                ArchaicLevel::A1
            } else {
                ArchaicLevel::A2
            };
        }

        // A0/A1: 256-color TERM variants depend on COLORTERM for TrueColor vs 256-color.
        if t.ends_with("-256color") || t.ends_with("256color") {
            return if ct_truecolor {
                ArchaicLevel::A0
            } else {
                ArchaicLevel::A1
            };
        }

        // Explicitly modern TrueColor terminals.
        if t.ends_with("-direct")
            || t.ends_with("-truecolor")
            || t == "xterm-kitty"
            || t == "kitty"
            || t == "alacritty"
            || t == "wezterm"
            || t == "foot"
            || t.starts_with("foot-")
            || t == "ghostty"
            || t == "xterm-ghostty"
            || t == "rio"
            || t == "contour"
        {
            return ArchaicLevel::A0;
        }

        // Unknown TERM: honor COLORTERM if given, otherwise stay conservative at A2.
        if ct_truecolor {
            ArchaicLevel::A0
        } else if ct_256 {
            ArchaicLevel::A1
        } else {
            ArchaicLevel::A2
        }
    }

    /// Resolves `archaic_level` and capability flags under server-side `policy` (O-25).
    ///
    /// When `policy` is [`ArchaicPolicy::Forced`], client `term` / `colorterm` hints are
    /// recorded for diagnostics only and cannot escalate or alter the forced level.
    pub fn resolve_archaic(
        &mut self,
        term: Option<&str>,
        colorterm: Option<&str>,
        policy: ArchaicPolicy,
    ) {
        self.archaic_policy = policy;
        if let Some(t) = term {
            // An empty `TERM` is kept (as `Some("")`): it means "no capability" and resolves to A5.
            self.term_name = Some(sanitize_env_token(t));
        }
        if let Some(c) = colorterm {
            let clean = sanitize_env_token(c);
            if !clean.is_empty() {
                self.colorterm = Some(clean);
            }
        }

        let level = match policy {
            ArchaicPolicy::Forced(lvl) => lvl,
            ArchaicPolicy::Auto => {
                let detected = Self::detect_archaic_level(self.term_name.as_deref(), self.colorterm.as_deref());
                // Hints may only be as capable as what the terminal's own replies allowed.
                self.reply_floor.map_or(detected, |f| detected.max(f))
            }
        };
        self.apply_archaic_level(level);
    }

    /// A device reply lowered the level: remember it as a floor so later hints (a late
    /// `COLORTERM`, a repeated `pty-req`) cannot undo it (A-05).
    fn lower_by_reply(&mut self, level: ArchaicLevel) {
        self.reply_floor = Some(self.reply_floor.map_or(level, |f| f.max(level)));
        self.apply_archaic_level(level);
    }

    /// Clamps profile capabilities to match `level`.
    pub fn apply_archaic_level(&mut self, level: ArchaicLevel) {
        self.archaic_level = level;
        self.color_depth = level.color_depth();
        if !level.allows_mouse() {
            self.supports_sgr_mouse = false;
        }
        if !level.allows_graphics() {
            self.supports_kitty_gfx = false;
            self.supports_sixel = false;
        }
        if level >= ArchaicLevel::A2 {
            self.supports_kitty_kbd = false;
        }
    }

    /// Parses raw device attribute sequences (DA1 / DECID / Kitty APC responses) from the terminal.
    ///
    /// Respects [`ArchaicPolicy::Forced`] (O-25): client replies can never override a forced
    /// server policy or escalate an archaic `TERM` (e.g. `vt100` / `vt52`) back to `A0`.
    pub fn parse_da1_response(&mut self, response: &[u8]) {
        let s = String::from_utf8_lossy(response);
        tracing::debug!("Parsing DA1 response: {}", response.escape_ascii());

        let kitty_ok = s.contains("\x1b_G") && s.contains("OK");
        let is_vt52 = s.contains("\x1b/Z") || s.contains("\x1b/K");
        let primary = da1_primary_code(&s);
        let is_vt100_class = matches!(primary, Some("1" | "6"));
        let is_vt220_plus = s.contains("?64")
            || s.contains("?62")
            || s.contains("?63")
            || s.contains("?65");
        let has_sixel = s.contains(";4;") || s.contains(";4c");

        match self.archaic_policy {
            ArchaicPolicy::Forced(lvl) => {
                if lvl == ArchaicLevel::A0 {
                    if kitty_ok {
                        self.supports_kitty_gfx = true;
                    }
                    if is_vt220_plus {
                        self.supports_sgr_mouse = true;
                        self.color_depth = ColorDepth::TrueColor;
                    }
                    if has_sixel {
                        self.supports_sixel = true;
                    }
                } else if lvl.allows_mouse() && is_vt220_plus {
                    self.supports_sgr_mouse = true;
                }
                self.apply_archaic_level(lvl);
            }
            ArchaicPolicy::Auto => {
                // A reply only ever moves a session towards a more constrained level, never
                // back up from `A5` (a line terminal gets no probe, so a reply is unsolicited).
                if self.archaic_level == ArchaicLevel::A5 {
                    return;
                }
                if is_vt52 {
                    self.lower_by_reply(ArchaicLevel::A4);
                    return;
                }
                if is_vt100_class && self.archaic_level < ArchaicLevel::A3 {
                    self.lower_by_reply(ArchaicLevel::A3);
                    return;
                }
                // Only `A0` gets the Kitty probe; a reply at any other level is unsolicited and
                // never raises the level (A-04).
                if kitty_ok && self.archaic_level.allows_graphics() {
                    self.supports_kitty_gfx = true;
                }
                if is_vt220_plus {
                    if self.archaic_level.allows_mouse() {
                        self.supports_sgr_mouse = true;
                    }
                    if self.archaic_level == ArchaicLevel::A0 {
                        self.color_depth = ColorDepth::TrueColor;
                    }
                }
                if has_sixel && self.archaic_level.allows_graphics() {
                    self.supports_sixel = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_da1_response_kitty_and_mouse() {
        let mut profile = TerminalProfile::default();
        let response = b"\x1b_Gi=31,s=1,v=1,a=q,t=d;OK\x1b\\\x1b[?62;c";
        profile.parse_da1_response(response);
        assert!(profile.supports_kitty_gfx);
        assert!(profile.supports_sgr_mouse);
        assert_eq!(profile.color_depth, ColorDepth::TrueColor);
    }

    #[test]
    fn test_computed_style_default_flex() {
        // T-7: ComputedStyle::default().flex is None
        assert_eq!(ComputedStyle::default().flex, None);
    }

    #[test]
    fn test_archaic_detection_from_term_and_colorterm() {
        assert_eq!(TerminalProfile::detect_archaic_level(Some("vt52"), None), ArchaicLevel::A4);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("dumb"), None), ArchaicLevel::A5);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("tty33"), None), ArchaicLevel::A5);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("unknown"), Some("truecolor")), ArchaicLevel::A5);
        assert_eq!(TerminalProfile::detect_archaic_level(Some(""), None), ArchaicLevel::A5);
        assert_eq!(TerminalProfile::detect_archaic_level(None, None), ArchaicLevel::A0);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("ttyS0x"), None), ArchaicLevel::A2);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("vt100"), Some("truecolor")), ArchaicLevel::A3);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("vt102"), None), ArchaicLevel::A3);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("vt220"), None), ArchaicLevel::A3);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("linux"), None), ArchaicLevel::A2);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("ansi"), None), ArchaicLevel::A2);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("cons25"), None), ArchaicLevel::A2);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("xterm"), None), ArchaicLevel::A2);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("xterm-256color"), None), ArchaicLevel::A1);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("screen-256color"), Some("256color")), ArchaicLevel::A1);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("xterm-256color"), Some("truecolor")), ArchaicLevel::A0);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("xterm-kitty"), None), ArchaicLevel::A0);
        assert_eq!(TerminalProfile::detect_archaic_level(Some("alacritty"), None), ArchaicLevel::A0);
    }

    #[test]
    fn test_archaic_policy_o25_server_overrides_client() {
        let mut forced = TerminalProfile::default();
        forced.resolve_archaic(Some("xterm-kitty"), Some("truecolor"), ArchaicPolicy::Forced(ArchaicLevel::A3));
        assert_eq!(forced.archaic_level, ArchaicLevel::A3);
        assert_eq!(forced.color_depth, ColorDepth::Monochrome);
        assert!(!forced.supports_sgr_mouse);

        // Client DA1 + Kitty APC reply cannot escalate past server policy.
        forced.parse_da1_response(b"\x1b_Gi=31;OK\x1b\\\x1b[?64;1;2;6;9;22c");
        assert_eq!(forced.archaic_level, ArchaicLevel::A3);
        assert_eq!(forced.color_depth, ColorDepth::Monochrome);
        assert!(!forced.supports_kitty_gfx);
        assert!(!forced.supports_sgr_mouse);
    }

    #[test]
    fn test_archaic_da1_detection_and_no_upgrade_for_vt100() {
        // VT100 DA1 downgrades auto profile to A3 and disables mouse.
        let mut p = TerminalProfile::default();
        p.parse_da1_response(b"\x1b[?1;2c");
        assert_eq!(p.archaic_level, ArchaicLevel::A3);
        assert_eq!(p.color_depth, ColorDepth::Monochrome);
        assert!(!p.supports_sgr_mouse);

        // TERM=vt100 must not be upgraded even if a modern emulator answers DA1 ?62.
        let mut vt = TerminalProfile::default();
        vt.resolve_archaic(Some("vt100"), None, ArchaicPolicy::Auto);
        vt.parse_da1_response(b"\x1b[?62;1;2;6;9c");
        assert_eq!(vt.archaic_level, ArchaicLevel::A3);
        assert!(!vt.supports_sgr_mouse);

        // VT52 DECID downgrades to A4.
        let mut vt52 = TerminalProfile::default();
        vt52.parse_da1_response(b"\x1b/Z");
        assert_eq!(vt52.archaic_level, ArchaicLevel::A4);
    }

    #[test]
    fn test_a5_dumb_is_line_oriented_and_da1_cannot_promote_it() {
        let mut p = TerminalProfile::default();
        p.resolve_archaic(Some("dumb"), Some("truecolor"), ArchaicPolicy::Auto);
        assert_eq!(p.archaic_level, ArchaicLevel::A5);
        assert!(p.archaic_level.is_line_oriented());
        assert!(!p.archaic_level.allows_mouse() && !p.archaic_level.allows_graphics());
        assert!(!p.archaic_level.allows_bsu_esu() && !p.archaic_level.allows_alt_screen());
        // Unsolicited replies (VT52 id, Kitty ack, VT100 DA1) never move an A5 session.
        p.parse_da1_response(b"\x1b/Z");
        p.parse_da1_response(b"\x1b_Gi=31;OK\x1b\\\x1b[?65;1;9c");
        assert_eq!(p.archaic_level, ArchaicLevel::A5);
        assert!(!p.supports_kitty_gfx && !p.supports_sgr_mouse);
        // An empty pty TERM is "no capability".
        let mut e = TerminalProfile::default();
        e.resolve_archaic(Some(""), None, ArchaicPolicy::Auto);
        assert_eq!(e.archaic_level, ArchaicLevel::A5);
        // Forced policy wins over a modern TERM (O-25), and parses from text.
        let mut f = TerminalProfile::default();
        f.resolve_archaic(Some("xterm-kitty"), Some("truecolor"), "a5".parse().unwrap());
        assert_eq!(f.archaic_level, ArchaicLevel::A5);
        assert!("A6".parse::<ArchaicLevel>().is_err());
    }
}
