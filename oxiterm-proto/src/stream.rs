//! Stream Media Packet (SMP) protocol (O-26, stage U.Stream).
//!
//! Generic, transport-independent framing for continuous media streams over a binary packet
//! boundary (WebSocket, WebTransport/QUIC, local IPC). All integers are little-endian and all
//! strings are `u8` length-prefixed UTF-8.
//!
//! # Opcode family (`0x40`..=`0x4F`)
//! - `0x40` `STREAM_CAPS` (C -> S): client capabilities, accepted kinds/codecs, and hard limits.
//! - `0x41` `STREAM_OPEN` (S -> C): open a stream targeting a DOM node (`target: NodeId`) and
//!   node rectangle (`x, y, w, h` in logical cells), with negotiated codec and TLV parameters.
//! - `0x42` `STREAM_DATA` (both): timed frame/unit or fragment payload (`seq`, `ts_us`, flags).
//! - `0x43` `STREAM_CTRL` (both): flow-control credits, keyframe-on-demand (`RequestKey`),
//!   pause/resume, quality hint, seek, reject, and node rectangle/clip updates (`UpdateRect`).
//! - `0x44` `STREAM_CLOSE` (both / S -> C): stream termination with reason code and short text.

use std::collections::VecDeque;
use std::fmt;

/// Client -> Server: announce accepted stream kinds, codecs, and resource ceilings.
pub const OP_STREAM_CAPS: u8 = 0x40;
/// Server -> Client: open a negotiated stream bound to a node id and rectangle.
pub const OP_STREAM_OPEN: u8 = 0x41;
/// Bidirectional: carry one stream unit or fragment.
pub const OP_STREAM_DATA: u8 = 0x42;
/// Bidirectional: stream control (credits, request_key, pause, resume, quality, seek, rect).
pub const OP_STREAM_CTRL: u8 = 0x43;
/// Server -> Client (or Client -> Server): close a stream with a reason code.
pub const OP_STREAM_CLOSE: u8 = 0x44;

/// Registered stream kind for video streams (`oxiterm-proto/registry/streams.txt`).
pub const KIND_VIDEO: &str = "video";
/// Registered video codec for Part 1: one complete JPEG per unit (`oxiterm-proto/registry/streams.txt`).
pub const CODEC_JPEG: &str = "image/jpeg";

/// Hard upper bound on a single SMP wire packet (4 MiB).
pub const MAX_STREAM_PACKET_BYTES: usize = 4 * 1024 * 1024;
/// Maximum capability entries per `STREAM_CAPS` packet.
pub const MAX_STREAM_CAPS_ENTRIES: usize = 16;
/// Maximum codec names per capability entry.
pub const MAX_STREAM_CODECS_PER_ENTRY: usize = 16;
/// Maximum TLV parameters per `STREAM_OPEN` / `STREAM_CTRL` packet.
pub const MAX_STREAM_PARAMS: usize = 32;
/// Maximum byte length of a single TLV parameter value (64 KiB).
pub const MAX_STREAM_PARAM_BYTES: usize = 64 * 1024;
/// Maximum byte length of any `u8`-prefixed string.
pub const MAX_STREAM_STR_BYTES: usize = 255;

/// Server hard ceilings for Part 1 video streaming.
pub const HARD_MAX_STREAMS_PER_CLIENT: u16 = 8;
/// Maximum negotiated video width in pixels.
pub const HARD_MAX_VIDEO_WIDTH: u32 = 1920;
/// Maximum negotiated video height in pixels.
pub const HARD_MAX_VIDEO_HEIGHT: u32 = 1080;
/// Maximum negotiated video frame rate (fps).
pub const HARD_MAX_VIDEO_FPS: u16 = 30;
/// Maximum negotiated JPEG frame payload in bytes (2 MiB).
pub const HARD_MAX_PAYLOAD_BYTES: u32 = 2 * 1024 * 1024;
/// Minimum usable negotiated stream payload ceiling in bytes (1 KiB).
pub const MIN_STREAM_PAYLOAD_BYTES: u32 = 1024;
/// Maximum absolute coordinate or extent (in logical cell units) accepted in a [`StreamRect`].
pub const MAX_STREAM_RECT_COORD: f32 = 1.0e5;
/// Maximum number of fragments allowed to compose a single reassembled unit.
pub const MAX_FRAGMENTS_PER_UNIT: usize = 512;

/// Embedded copy of the append-only stream registry for runtime/test verification.
pub const STREAM_REGISTRY_TXT: &str = include_str!("../registry/streams.txt");

/// Returns `true` if `kind` is present in the append-only stream registry.
pub fn is_registered_kind(kind: &str) -> bool {
    kind == KIND_VIDEO
}

/// Returns `true` if `(kind, codec)` is present in the append-only stream registry.
pub fn is_registered_codec(kind: &str, codec: &str) -> bool {
    kind == KIND_VIDEO && codec == CODEC_JPEG
}

/// Axis-aligned rectangle in logical cell units.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StreamRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl StreamRect {
    /// Creates a new rectangle.
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Returns `true` when all coordinates are finite, within [`MAX_STREAM_RECT_COORD`],
    /// and `w >= 0.0 && h >= 0.0`.
    pub fn is_valid(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.w.is_finite()
            && self.h.is_finite()
            && self.x.abs() <= MAX_STREAM_RECT_COORD
            && self.y.abs() <= MAX_STREAM_RECT_COORD
            && self.w >= 0.0
            && self.h >= 0.0
            && self.w <= MAX_STREAM_RECT_COORD
            && self.h <= MAX_STREAM_RECT_COORD
    }
}

/// Flags for [`StreamOpen`].
pub mod open_flags {
    /// Bidirectional stream (client may also send `STREAM_DATA`).
    pub const BIDI: u8 = 1 << 0;
    /// Old frames may be dropped under backpressure.
    pub const DROPPABLE: u8 = 1 << 1;
    /// Units must be delivered in sequence order when not dropped.
    pub const ORDERED: u8 = 1 << 2;
    pub(super) const KNOWN_MASK: u8 = BIDI | DROPPABLE | ORDERED;
}

/// Flags for [`StreamData`].
pub mod data_flags {
    /// Payload begins an independently decodable key unit (every JPEG frame sets this).
    pub const KEY: u8 = 1 << 0;
    /// Payload completes the current unit (always set for single-packet units).
    pub const END_OF_UNIT: u8 = 1 << 1;
    /// Packet is a fragment of a multi-packet unit.
    pub const FRAGMENT: u8 = 1 << 2;
    /// Packet may be dropped by sender queues under backpressure.
    pub const DROPPABLE: u8 = 1 << 3;
    pub(super) const KNOWN_MASK: u8 = KEY | END_OF_UNIT | FRAGMENT | DROPPABLE;
}

/// TLV parameter tags for [`StreamOpen`] and [`StreamCtrl`].
pub mod param_tag {
    pub const WIDTH: u8 = 1;
    pub const HEIGHT: u8 = 2;
    pub const FPS: u8 = 3;
    pub const SAMPLE_RATE: u8 = 4;
    pub const CODEC_CONFIG: u8 = 5;
    pub const LABEL: u8 = 6;
    pub const CLIP: u8 = 7;
    pub const RECT: u8 = 8;
    pub const CREDITS: u8 = 9;
    pub const REJECT_REASON: u8 = 10;
    pub const SEEK_US: u8 = 11;
}

/// Typed TLV parameter carried by [`StreamOpen`] or [`StreamCtrl`].
#[derive(Debug, Clone, PartialEq)]
pub enum StreamParam {
    /// Pixel width (`u32le`).
    Width(u32),
    /// Pixel height (`u32le`).
    Height(u32),
    /// Target frame rate (`u16le`).
    Fps(u16),
    /// Audio sample rate (`u32le`, reserved for future audio streams).
    SampleRate(u32),
    /// Out-of-band codec configuration bytes.
    CodecConfig(Vec<u8>),
    /// Human-readable fallback/label text (`alt`).
    Label(String),
    /// Optional clip rectangle in logical cell units.
    Clip(StreamRect),
    /// Updated node rectangle in logical cell units (`STREAM_CTRL::UpdateRect`).
    Rect(StreamRect),
    /// Flow-control credit grant (`u32le`).
    Credits(u32),
    /// Rejection reason code (`u8`).
    RejectReason(u8),
    /// Seek position in microseconds (`u64le`).
    SeekUs(u64),
    /// Forward-compatible unknown TLV parameter.
    Unknown { tag: u8, value: Vec<u8> },
}

/// One capability entry announced by the client in [`StreamCaps`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamCap {
    pub kind: String,
    pub codecs: Vec<String>,
    pub max_width: u32,
    pub max_height: u32,
    pub max_fps: u16,
    pub max_payload_bytes: u32,
}

/// `0x40` `STREAM_CAPS` (C -> S).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamCaps {
    pub max_streams: u16,
    pub entries: Vec<StreamCap>,
}

/// Hard server-side limits applied during codec/capability negotiation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerStreamLimits {
    pub max_streams: u16,
    pub max_width: u32,
    pub max_height: u32,
    pub max_fps: u16,
    pub max_payload_bytes: u32,
}

impl Default for ServerStreamLimits {
    fn default() -> Self {
        Self {
            max_streams: HARD_MAX_STREAMS_PER_CLIENT,
            max_width: HARD_MAX_VIDEO_WIDTH,
            max_height: HARD_MAX_VIDEO_HEIGHT,
            max_fps: HARD_MAX_VIDEO_FPS,
            max_payload_bytes: HARD_MAX_PAYLOAD_BYTES,
        }
    }
}

/// Outcome of per-client codec and limit negotiation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NegotiatedStream {
    pub kind: String,
    pub codec: String,
    pub max_width: u32,
    pub max_height: u32,
    pub max_fps: u16,
    pub max_payload_bytes: u32,
    pub max_streams: u16,
}

impl StreamCaps {
    /// Negotiates a `(kind, codec)` and clamped resource bounds against `supported_codecs` and
    /// `server_limits`. Returns `None` if the client cannot open streams (`max_streams == 0`),
    /// does not support `kind`, shares no codec in `supported_codecs`, or announces zero limits.
    pub fn negotiate(
        &self,
        kind: &str,
        supported_codecs: &[&str],
        server_limits: &ServerStreamLimits,
    ) -> Option<NegotiatedStream> {
        let max_streams = self.max_streams.min(server_limits.max_streams);
        if max_streams == 0 {
            return None;
        }
        let entry = self.entries.iter().find(|e| e.kind == kind)?;
        let codec = entry
            .codecs
            .iter()
            .find(|c| supported_codecs.contains(&c.as_str()))?
            .clone();
        let max_width = entry.max_width.min(server_limits.max_width);
        let max_height = entry.max_height.min(server_limits.max_height);
        let max_fps = entry.max_fps.min(server_limits.max_fps);
        let max_payload_bytes = entry.max_payload_bytes.min(server_limits.max_payload_bytes);
        if max_width == 0
            || max_height == 0
            || max_fps == 0
            || max_payload_bytes < MIN_STREAM_PAYLOAD_BYTES
        {
            return None;
        }
        Some(NegotiatedStream {
            kind: kind.to_string(),
            codec,
            max_width,
            max_height,
            max_fps,
            max_payload_bytes,
            max_streams,
        })
    }
}

/// `0x41` `STREAM_OPEN` (S -> C).
#[derive(Debug, Clone, PartialEq)]
pub struct StreamOpen {
    pub stream_id: u32,
    pub kind: String,
    pub codec: String,
    /// DOM node id (`0` = none / script stream).
    pub target: u32,
    /// Node rectangle in logical cell units.
    pub rect: StreamRect,
    pub flags: u8,
    pub params: Vec<StreamParam>,
}

impl StreamOpen {
    /// Returns the `Width` param if present.
    pub fn width(&self) -> Option<u32> {
        self.params.iter().find_map(|p| match p {
            StreamParam::Width(v) => Some(*v),
            _ => None,
        })
    }

    /// Returns the `Height` param if present.
    pub fn height(&self) -> Option<u32> {
        self.params.iter().find_map(|p| match p {
            StreamParam::Height(v) => Some(*v),
            _ => None,
        })
    }

    /// Returns the `Fps` param if present.
    pub fn fps(&self) -> Option<u16> {
        self.params.iter().find_map(|p| match p {
            StreamParam::Fps(v) => Some(*v),
            _ => None,
        })
    }

    /// Returns the optional `Clip` rect param if present.
    pub fn clip(&self) -> Option<StreamRect> {
        self.params.iter().find_map(|p| match p {
            StreamParam::Clip(r) => Some(*r),
            _ => None,
        })
    }

    /// Returns the fallback `Label` (`alt`) param if present.
    pub fn label(&self) -> Option<&str> {
        self.params.iter().find_map(|p| match p {
            StreamParam::Label(s) => Some(s.as_str()),
            _ => None,
        })
    }
}

/// `0x42` `STREAM_DATA` (both).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamData {
    pub stream_id: u32,
    pub seq: u32,
    pub ts_us: u64,
    pub flags: u8,
    pub payload: Vec<u8>,
}

/// Control operation for `0x43` `STREAM_CTRL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum StreamCtrlOp {
    Credit = 1,
    RequestKey = 2,
    Pause = 3,
    Resume = 4,
    QualityHint = 5,
    Reject = 6,
    Seek = 7,
    UpdateRect = 8,
}

impl StreamCtrlOp {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Credit),
            2 => Some(Self::RequestKey),
            3 => Some(Self::Pause),
            4 => Some(Self::Resume),
            5 => Some(Self::QualityHint),
            6 => Some(Self::Reject),
            7 => Some(Self::Seek),
            8 => Some(Self::UpdateRect),
            _ => None,
        }
    }
}

/// `0x43` `STREAM_CTRL` (both).
#[derive(Debug, Clone, PartialEq)]
pub struct StreamCtrl {
    pub stream_id: u32,
    pub op: StreamCtrlOp,
    pub params: Vec<StreamParam>,
}

impl StreamCtrl {
    /// Builds a `RequestKey` control packet (keyframe on demand).
    pub fn request_key(stream_id: u32) -> Self {
        Self { stream_id, op: StreamCtrlOp::RequestKey, params: Vec::new() }
    }

    /// Builds a `Credit` flow-control grant packet.
    pub fn credit(stream_id: u32, credits: u32) -> Self {
        Self { stream_id, op: StreamCtrlOp::Credit, params: vec![StreamParam::Credits(credits)] }
    }

    /// Builds a `Pause` packet.
    pub fn pause(stream_id: u32) -> Self {
        Self { stream_id, op: StreamCtrlOp::Pause, params: Vec::new() }
    }

    /// Builds a `Resume` packet.
    pub fn resume(stream_id: u32) -> Self {
        Self { stream_id, op: StreamCtrlOp::Resume, params: Vec::new() }
    }

    /// Builds an `UpdateRect` packet for moving/resizing/clipping a stream node in place.
    pub fn update_rect(stream_id: u32, rect: StreamRect, clip: Option<StreamRect>) -> Self {
        let mut params = vec![StreamParam::Rect(rect)];
        if let Some(c) = clip {
            params.push(StreamParam::Clip(c));
        }
        Self { stream_id, op: StreamCtrlOp::UpdateRect, params }
    }

    /// Extracts the `Credits` value if present.
    pub fn credits(&self) -> Option<u32> {
        self.params.iter().find_map(|p| match p {
            StreamParam::Credits(v) => Some(*v),
            _ => None,
        })
    }

    /// Extracts the updated `Rect` if present.
    pub fn rect(&self) -> Option<StreamRect> {
        self.params.iter().find_map(|p| match p {
            StreamParam::Rect(r) => Some(*r),
            _ => None,
        })
    }

    /// Extracts the updated `Clip` if present.
    pub fn clip(&self) -> Option<StreamRect> {
        self.params.iter().find_map(|p| match p {
            StreamParam::Clip(r) => Some(*r),
            _ => None,
        })
    }
}

/// Reason code for `0x44` `STREAM_CLOSE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum StreamCloseReason {
    Normal = 0,
    Ended = 1,
    Error = 2,
    UnsupportedCodec = 3,
    LimitExceeded = 4,
    PolicyDenied = 5,
    Replaced = 6,
}

impl StreamCloseReason {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Normal),
            1 => Some(Self::Ended),
            2 => Some(Self::Error),
            3 => Some(Self::UnsupportedCodec),
            4 => Some(Self::LimitExceeded),
            5 => Some(Self::PolicyDenied),
            6 => Some(Self::Replaced),
            _ => None,
        }
    }
}

/// `0x44` `STREAM_CLOSE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamClose {
    pub stream_id: u32,
    pub reason: StreamCloseReason,
    pub text: String,
}

/// Any decoded SMP packet in the `0x40`..=`0x44` family.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamPacket {
    Caps(StreamCaps),
    Open(StreamOpen),
    Data(StreamData),
    Ctrl(StreamCtrl),
    Close(StreamClose),
}

/// Errors produced when encoding or decoding SMP packets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamWireError {
    Empty,
    UnknownOpcode(u8),
    Truncated,
    TrailingBytes,
    PacketTooLarge,
    InvalidStreamId,
    InvalidFlags(u8),
    InvalidUtf8,
    InvalidName,
    InvalidRect,
    InvalidCtrlOp(u8),
    InvalidCloseReason(u8),
    InvalidParamLen(u8, usize),
    LimitExceeded(&'static str),
    ContradictoryFields(&'static str),
}

impl fmt::Display for StreamWireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "empty stream packet"),
            Self::UnknownOpcode(op) => write!(f, "unknown stream opcode {op:#04x}"),
            Self::Truncated => write!(f, "truncated stream packet"),
            Self::TrailingBytes => write!(f, "trailing bytes in stream packet"),
            Self::PacketTooLarge => write!(f, "stream packet exceeds maximum size"),
            Self::InvalidStreamId => write!(f, "stream_id must be non-zero"),
            Self::InvalidFlags(fl) => write!(f, "unknown stream flags {fl:#04x}"),
            Self::InvalidUtf8 => write!(f, "invalid UTF-8 in stream packet"),
            Self::InvalidName => write!(f, "invalid stream registry name"),
            Self::InvalidRect => write!(f, "invalid non-finite, negative, or oversized stream rectangle"),
            Self::InvalidCtrlOp(op) => write!(f, "unknown stream ctrl op {op}"),
            Self::InvalidCloseReason(r) => write!(f, "unknown stream close reason {r}"),
            Self::InvalidParamLen(tag, len) => write!(f, "invalid TLV length {len} for tag {tag}"),
            Self::LimitExceeded(what) => write!(f, "stream packet limit exceeded: {what}"),
            Self::ContradictoryFields(what) => write!(f, "contradictory stream packet fields: {what}"),
        }
    }
}

impl std::error::Error for StreamWireError {}

fn is_valid_registry_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_STREAM_STR_BYTES
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'/' | b'.' | b'_' | b'-' | b'+'))
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], StreamWireError> {
        let end = self.pos.checked_add(n).ok_or(StreamWireError::Truncated)?;
        if end > self.buf.len() {
            return Err(StreamWireError::Truncated);
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, StreamWireError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, StreamWireError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, StreamWireError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, StreamWireError> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }

    fn f32(&mut self) -> Result<f32, StreamWireError> {
        let b = self.take(4)?;
        let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        if !v.is_finite() {
            return Err(StreamWireError::InvalidRect);
        }
        Ok(v)
    }

    fn rect(&mut self) -> Result<StreamRect, StreamWireError> {
        let r = StreamRect { x: self.f32()?, y: self.f32()?, w: self.f32()?, h: self.f32()? };
        if !r.is_valid() {
            return Err(StreamWireError::InvalidRect);
        }
        Ok(r)
    }

    fn string(&mut self) -> Result<String, StreamWireError> {
        let len = usize::from(self.u8()?);
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes).map(str::to_string).map_err(|_| StreamWireError::InvalidUtf8)
    }

    fn registry_name(&mut self) -> Result<String, StreamWireError> {
        let s = self.string()?;
        if !is_valid_registry_name(&s) {
            return Err(StreamWireError::InvalidName);
        }
        Ok(s)
    }

    fn params(&mut self) -> Result<Vec<StreamParam>, StreamWireError> {
        let count = usize::from(self.u8()?);
        if count > MAX_STREAM_PARAMS {
            return Err(StreamWireError::LimitExceeded("tlv_count"));
        }
        let mut out = Vec::with_capacity(count.min(MAX_STREAM_PARAMS));
        for _ in 0..count {
            let tag = self.u8()?;
            let len = usize::from(self.u16()?);
            if len > MAX_STREAM_PARAM_BYTES {
                return Err(StreamWireError::LimitExceeded("tlv_value"));
            }
            let val = self.take(len)?;
            let param = match tag {
                param_tag::WIDTH => {
                    if len != 4 {
                        return Err(StreamWireError::InvalidParamLen(tag, len));
                    }
                    StreamParam::Width(u32::from_le_bytes([val[0], val[1], val[2], val[3]]))
                }
                param_tag::HEIGHT => {
                    if len != 4 {
                        return Err(StreamWireError::InvalidParamLen(tag, len));
                    }
                    StreamParam::Height(u32::from_le_bytes([val[0], val[1], val[2], val[3]]))
                }
                param_tag::FPS => {
                    if len != 2 {
                        return Err(StreamWireError::InvalidParamLen(tag, len));
                    }
                    StreamParam::Fps(u16::from_le_bytes([val[0], val[1]]))
                }
                param_tag::SAMPLE_RATE => {
                    if len != 4 {
                        return Err(StreamWireError::InvalidParamLen(tag, len));
                    }
                    StreamParam::SampleRate(u32::from_le_bytes([val[0], val[1], val[2], val[3]]))
                }
                param_tag::CODEC_CONFIG => StreamParam::CodecConfig(val.to_vec()),
                param_tag::LABEL => {
                    if len > MAX_STREAM_STR_BYTES {
                        return Err(StreamWireError::InvalidParamLen(tag, len));
                    }
                    let s = std::str::from_utf8(val).map_err(|_| StreamWireError::InvalidUtf8)?;
                    StreamParam::Label(s.to_string())
                }
                param_tag::CLIP | param_tag::RECT => {
                    if len != 16 {
                        return Err(StreamWireError::InvalidParamLen(tag, len));
                    }
                    let mut sub = Reader::new(val);
                    let r = sub.rect()?;
                    if tag == param_tag::CLIP {
                        StreamParam::Clip(r)
                    } else {
                        StreamParam::Rect(r)
                    }
                }
                param_tag::CREDITS => {
                    if len != 4 {
                        return Err(StreamWireError::InvalidParamLen(tag, len));
                    }
                    StreamParam::Credits(u32::from_le_bytes([val[0], val[1], val[2], val[3]]))
                }
                param_tag::REJECT_REASON => {
                    if len != 1 {
                        return Err(StreamWireError::InvalidParamLen(tag, len));
                    }
                    StreamParam::RejectReason(val[0])
                }
                param_tag::SEEK_US => {
                    if len != 8 {
                        return Err(StreamWireError::InvalidParamLen(tag, len));
                    }
                    StreamParam::SeekUs(u64::from_le_bytes([
                        val[0], val[1], val[2], val[3], val[4], val[5], val[6], val[7],
                    ]))
                }
                _ => StreamParam::Unknown { tag, value: val.to_vec() },
            };
            out.push(param);
        }
        Ok(out)
    }

    fn finish(self) -> Result<(), StreamWireError> {
        if self.remaining() != 0 {
            return Err(StreamWireError::TrailingBytes);
        }
        Ok(())
    }
}

fn push_str(out: &mut Vec<u8>, s: &str) -> Result<(), StreamWireError> {
    if s.len() > MAX_STREAM_STR_BYTES {
        return Err(StreamWireError::LimitExceeded("string"));
    }
    out.push(s.len() as u8);
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

fn push_registry_name(out: &mut Vec<u8>, s: &str) -> Result<(), StreamWireError> {
    if !is_valid_registry_name(s) {
        return Err(StreamWireError::InvalidName);
    }
    push_str(out, s)
}

fn push_rect(out: &mut Vec<u8>, r: StreamRect) -> Result<(), StreamWireError> {
    if !r.is_valid() {
        return Err(StreamWireError::InvalidRect);
    }
    out.extend_from_slice(&r.x.to_le_bytes());
    out.extend_from_slice(&r.y.to_le_bytes());
    out.extend_from_slice(&r.w.to_le_bytes());
    out.extend_from_slice(&r.h.to_le_bytes());
    Ok(())
}

fn push_tlv(out: &mut Vec<u8>, tag: u8, val: &[u8]) -> Result<(), StreamWireError> {
    if val.len() > MAX_STREAM_PARAM_BYTES {
        return Err(StreamWireError::LimitExceeded("tlv_value"));
    }
    out.push(tag);
    out.extend_from_slice(&(val.len() as u16).to_le_bytes());
    out.extend_from_slice(val);
    Ok(())
}

fn push_params(out: &mut Vec<u8>, params: &[StreamParam]) -> Result<(), StreamWireError> {
    if params.len() > MAX_STREAM_PARAMS {
        return Err(StreamWireError::LimitExceeded("tlv_count"));
    }
    out.push(params.len() as u8);
    for p in params {
        match p {
            StreamParam::Width(v) => push_tlv(out, param_tag::WIDTH, &v.to_le_bytes())?,
            StreamParam::Height(v) => push_tlv(out, param_tag::HEIGHT, &v.to_le_bytes())?,
            StreamParam::Fps(v) => push_tlv(out, param_tag::FPS, &v.to_le_bytes())?,
            StreamParam::SampleRate(v) => push_tlv(out, param_tag::SAMPLE_RATE, &v.to_le_bytes())?,
            StreamParam::CodecConfig(b) => push_tlv(out, param_tag::CODEC_CONFIG, b)?,
            StreamParam::Label(s) => {
                if s.len() > MAX_STREAM_STR_BYTES {
                    return Err(StreamWireError::LimitExceeded("label"));
                }
                push_tlv(out, param_tag::LABEL, s.as_bytes())?;
            }
            StreamParam::Clip(r) => {
                let mut buf = Vec::with_capacity(16);
                push_rect(&mut buf, *r)?;
                push_tlv(out, param_tag::CLIP, &buf)?;
            }
            StreamParam::Rect(r) => {
                let mut buf = Vec::with_capacity(16);
                push_rect(&mut buf, *r)?;
                push_tlv(out, param_tag::RECT, &buf)?;
            }
            StreamParam::Credits(v) => push_tlv(out, param_tag::CREDITS, &v.to_le_bytes())?,
            StreamParam::RejectReason(v) => push_tlv(out, param_tag::REJECT_REASON, &[*v])?,
            StreamParam::SeekUs(v) => push_tlv(out, param_tag::SEEK_US, &v.to_le_bytes())?,
            StreamParam::Unknown { tag, value } => {
                if (param_tag::WIDTH..=param_tag::SEEK_US).contains(tag) {
                    return Err(StreamWireError::ContradictoryFields("known_tag_in_unknown"));
                }
                push_tlv(out, *tag, value)?;
            }
        }
    }
    Ok(())
}

fn validate_unique_known_params(params: &[StreamParam]) -> Result<(), StreamWireError> {
    let mut seen: u16 = 0;
    for p in params {
        let bit = match p {
            StreamParam::Width(_) => Some(param_tag::WIDTH),
            StreamParam::Height(_) => Some(param_tag::HEIGHT),
            StreamParam::Fps(_) => Some(param_tag::FPS),
            StreamParam::SampleRate(_) => Some(param_tag::SAMPLE_RATE),
            StreamParam::CodecConfig(_) => Some(param_tag::CODEC_CONFIG),
            StreamParam::Label(_) => Some(param_tag::LABEL),
            StreamParam::Clip(_) => Some(param_tag::CLIP),
            StreamParam::Rect(_) => Some(param_tag::RECT),
            StreamParam::Credits(_) => Some(param_tag::CREDITS),
            StreamParam::RejectReason(_) => Some(param_tag::REJECT_REASON),
            StreamParam::SeekUs(_) => Some(param_tag::SEEK_US),
            StreamParam::Unknown { .. } => None,
        };
        if let Some(tag) = bit {
            let mask = 1u16 << tag;
            if seen & mask != 0 {
                return Err(StreamWireError::ContradictoryFields("duplicate_tlv_tag"));
            }
            seen |= mask;
        }
    }
    Ok(())
}

fn validate_caps_entries(entries: &[StreamCap]) -> Result<(), StreamWireError> {
    for (i, e) in entries.iter().enumerate() {
        if entries[..i].iter().any(|prev| prev.kind == e.kind) {
            return Err(StreamWireError::ContradictoryFields("duplicate_caps_kind"));
        }
    }
    Ok(())
}

fn validate_open_params(params: &[StreamParam]) -> Result<(), StreamWireError> {
    validate_unique_known_params(params)?;
    for p in params {
        match p {
            StreamParam::Width(0) => {
                return Err(StreamWireError::ContradictoryFields("zero_width"));
            }
            StreamParam::Height(0) => {
                return Err(StreamWireError::ContradictoryFields("zero_height"));
            }
            StreamParam::Fps(0) => {
                return Err(StreamWireError::ContradictoryFields("zero_fps"));
            }
            StreamParam::SampleRate(0) => {
                return Err(StreamWireError::ContradictoryFields("zero_sample_rate"));
            }
            _ => {}
        }
    }
    Ok(())
}

fn validate_data_frame(flags: u8, payload_len: usize) -> Result<(), StreamWireError> {
    let is_frag = (flags & data_flags::FRAGMENT) != 0;
    let is_end = (flags & data_flags::END_OF_UNIT) != 0;
    if !is_frag && !is_end {
        return Err(StreamWireError::ContradictoryFields("data_neither_fragment_nor_end"));
    }
    if is_frag && payload_len == 0 {
        return Err(StreamWireError::ContradictoryFields("empty_fragment"));
    }
    Ok(())
}

fn validate_ctrl_params(op: StreamCtrlOp, params: &[StreamParam]) -> Result<(), StreamWireError> {
    validate_unique_known_params(params)?;
    match op {
        StreamCtrlOp::Credit => {
            if !params.iter().any(|p| matches!(p, StreamParam::Credits(_))) {
                return Err(StreamWireError::ContradictoryFields("credit_missing_param"));
            }
        }
        StreamCtrlOp::UpdateRect => {
            if !params.iter().any(|p| matches!(p, StreamParam::Rect(_))) {
                return Err(StreamWireError::ContradictoryFields("update_rect_missing_param"));
            }
        }
        StreamCtrlOp::Reject => {
            if !params.iter().any(|p| matches!(p, StreamParam::RejectReason(_))) {
                return Err(StreamWireError::ContradictoryFields("reject_missing_param"));
            }
        }
        StreamCtrlOp::Seek => {
            if !params.iter().any(|p| matches!(p, StreamParam::SeekUs(_))) {
                return Err(StreamWireError::ContradictoryFields("seek_missing_param"));
            }
        }
        StreamCtrlOp::RequestKey
        | StreamCtrlOp::Pause
        | StreamCtrlOp::Resume
        | StreamCtrlOp::QualityHint => {}
    }
    Ok(())
}

/// Encodes a `0x42 STREAM_DATA` packet directly from a borrowed payload slice without cloning it first.
pub fn encode_stream_data(
    stream_id: u32,
    seq: u32,
    ts_us: u64,
    flags: u8,
    payload: &[u8],
) -> Result<Vec<u8>, StreamWireError> {
    if stream_id == 0 {
        return Err(StreamWireError::InvalidStreamId);
    }
    if flags & !data_flags::KNOWN_MASK != 0 {
        return Err(StreamWireError::InvalidFlags(flags));
    }
    validate_data_frame(flags, payload.len())?;
    let header_len = 1 + 4 + 4 + 8 + 1 + 4;
    if header_len + payload.len() > MAX_STREAM_PACKET_BYTES {
        return Err(StreamWireError::PacketTooLarge);
    }
    let mut out = Vec::with_capacity(header_len + payload.len());
    out.push(OP_STREAM_DATA);
    out.extend_from_slice(&stream_id.to_le_bytes());
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&ts_us.to_le_bytes());
    out.push(flags);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

impl StreamPacket {
    /// Encodes this SMP packet to wire bytes.
    pub fn encode(&self) -> Result<Vec<u8>, StreamWireError> {
        let mut out = Vec::new();
        match self {
            Self::Caps(c) => {
                if c.entries.len() > MAX_STREAM_CAPS_ENTRIES {
                    return Err(StreamWireError::LimitExceeded("caps_entries"));
                }
                validate_caps_entries(&c.entries)?;
                out.push(OP_STREAM_CAPS);
                out.extend_from_slice(&c.max_streams.to_le_bytes());
                out.push(c.entries.len() as u8);
                for entry in &c.entries {
                    if entry.codecs.len() > MAX_STREAM_CODECS_PER_ENTRY {
                        return Err(StreamWireError::LimitExceeded("caps_codecs"));
                    }
                    push_registry_name(&mut out, &entry.kind)?;
                    out.extend_from_slice(&entry.max_width.to_le_bytes());
                    out.extend_from_slice(&entry.max_height.to_le_bytes());
                    out.extend_from_slice(&entry.max_fps.to_le_bytes());
                    out.extend_from_slice(&entry.max_payload_bytes.to_le_bytes());
                    out.push(entry.codecs.len() as u8);
                    for codec in &entry.codecs {
                        push_registry_name(&mut out, codec)?;
                    }
                }
            }
            Self::Open(o) => {
                if o.stream_id == 0 {
                    return Err(StreamWireError::InvalidStreamId);
                }
                if o.flags & !open_flags::KNOWN_MASK != 0 {
                    return Err(StreamWireError::InvalidFlags(o.flags));
                }
                validate_open_params(&o.params)?;
                out.push(OP_STREAM_OPEN);
                out.extend_from_slice(&o.stream_id.to_le_bytes());
                push_registry_name(&mut out, &o.kind)?;
                push_registry_name(&mut out, &o.codec)?;
                out.extend_from_slice(&o.target.to_le_bytes());
                push_rect(&mut out, o.rect)?;
                out.push(o.flags);
                push_params(&mut out, &o.params)?;
            }
            Self::Data(d) => {
                if d.stream_id == 0 {
                    return Err(StreamWireError::InvalidStreamId);
                }
                if d.flags & !data_flags::KNOWN_MASK != 0 {
                    return Err(StreamWireError::InvalidFlags(d.flags));
                }
                validate_data_frame(d.flags, d.payload.len())?;
                let header_len = 1 + 4 + 4 + 8 + 1 + 4;
                if header_len + d.payload.len() > MAX_STREAM_PACKET_BYTES {
                    return Err(StreamWireError::PacketTooLarge);
                }
                out.reserve(header_len + d.payload.len());
                out.push(OP_STREAM_DATA);
                out.extend_from_slice(&d.stream_id.to_le_bytes());
                out.extend_from_slice(&d.seq.to_le_bytes());
                out.extend_from_slice(&d.ts_us.to_le_bytes());
                out.push(d.flags);
                out.extend_from_slice(&(d.payload.len() as u32).to_le_bytes());
                out.extend_from_slice(&d.payload);
            }
            Self::Ctrl(c) => {
                if c.stream_id == 0 {
                    return Err(StreamWireError::InvalidStreamId);
                }
                validate_ctrl_params(c.op, &c.params)?;
                out.push(OP_STREAM_CTRL);
                out.extend_from_slice(&c.stream_id.to_le_bytes());
                out.push(c.op as u8);
                push_params(&mut out, &c.params)?;
            }
            Self::Close(c) => {
                if c.stream_id == 0 {
                    return Err(StreamWireError::InvalidStreamId);
                }
                out.push(OP_STREAM_CLOSE);
                out.extend_from_slice(&c.stream_id.to_le_bytes());
                out.push(c.reason as u8);
                push_str(&mut out, &c.text)?;
            }
        }
        if out.len() > MAX_STREAM_PACKET_BYTES {
            return Err(StreamWireError::PacketTooLarge);
        }
        Ok(out)
    }

    /// Decodes an SMP packet from wire bytes without panicking or unbounded allocation.
    pub fn decode(bytes: &[u8]) -> Result<Self, StreamWireError> {
        if bytes.is_empty() {
            return Err(StreamWireError::Empty);
        }
        if bytes.len() > MAX_STREAM_PACKET_BYTES {
            return Err(StreamWireError::PacketTooLarge);
        }
        let mut r = Reader::new(bytes);
        let op = r.u8()?;
        let pkt = match op {
            OP_STREAM_CAPS => {
                let max_streams = r.u16()?;
                let count = usize::from(r.u8()?);
                if count > MAX_STREAM_CAPS_ENTRIES {
                    return Err(StreamWireError::LimitExceeded("caps_entries"));
                }
                let mut entries = Vec::with_capacity(count);
                for _ in 0..count {
                    let kind = r.registry_name()?;
                    let max_width = r.u32()?;
                    let max_height = r.u32()?;
                    let max_fps = r.u16()?;
                    let max_payload_bytes = r.u32()?;
                    let ncodecs = usize::from(r.u8()?);
                    if ncodecs > MAX_STREAM_CODECS_PER_ENTRY {
                        return Err(StreamWireError::LimitExceeded("caps_codecs"));
                    }
                    let mut codecs = Vec::with_capacity(ncodecs);
                    for _ in 0..ncodecs {
                        codecs.push(r.registry_name()?);
                    }
                    entries.push(StreamCap {
                        kind,
                        codecs,
                        max_width,
                        max_height,
                        max_fps,
                        max_payload_bytes,
                    });
                }
                validate_caps_entries(&entries)?;
                Self::Caps(StreamCaps { max_streams, entries })
            }
            OP_STREAM_OPEN => {
                let stream_id = r.u32()?;
                if stream_id == 0 {
                    return Err(StreamWireError::InvalidStreamId);
                }
                let kind = r.registry_name()?;
                let codec = r.registry_name()?;
                let target = r.u32()?;
                let rect = r.rect()?;
                let flags = r.u8()?;
                if flags & !open_flags::KNOWN_MASK != 0 {
                    return Err(StreamWireError::InvalidFlags(flags));
                }
                let params = r.params()?;
                validate_open_params(&params)?;
                Self::Open(StreamOpen { stream_id, kind, codec, target, rect, flags, params })
            }
            OP_STREAM_DATA => {
                let stream_id = r.u32()?;
                if stream_id == 0 {
                    return Err(StreamWireError::InvalidStreamId);
                }
                let seq = r.u32()?;
                let ts_us = r.u64()?;
                let flags = r.u8()?;
                if flags & !data_flags::KNOWN_MASK != 0 {
                    return Err(StreamWireError::InvalidFlags(flags));
                }
                let len = usize::try_from(r.u32()?).map_err(|_| StreamWireError::PacketTooLarge)?;
                if len > r.remaining() {
                    return Err(StreamWireError::Truncated);
                }
                validate_data_frame(flags, len)?;
                let payload = r.take(len)?.to_vec();
                Self::Data(StreamData { stream_id, seq, ts_us, flags, payload })
            }
            OP_STREAM_CTRL => {
                let stream_id = r.u32()?;
                if stream_id == 0 {
                    return Err(StreamWireError::InvalidStreamId);
                }
                let raw_op = r.u8()?;
                let op = StreamCtrlOp::from_u8(raw_op).ok_or(StreamWireError::InvalidCtrlOp(raw_op))?;
                let params = r.params()?;
                validate_ctrl_params(op, &params)?;
                Self::Ctrl(StreamCtrl { stream_id, op, params })
            }
            OP_STREAM_CLOSE => {
                let stream_id = r.u32()?;
                if stream_id == 0 {
                    return Err(StreamWireError::InvalidStreamId);
                }
                let raw_reason = r.u8()?;
                let reason = StreamCloseReason::from_u8(raw_reason)
                    .ok_or(StreamWireError::InvalidCloseReason(raw_reason))?;
                let text = r.string()?;
                Self::Close(StreamClose { stream_id, reason, text })
            }
            _ => return Err(StreamWireError::UnknownOpcode(op)),
        };
        r.finish()?;
        Ok(pkt)
    }
}

/// Errors returned by [`FragmentReassembler::push`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReassemblyError {
    /// Combined fragment payload exceeded the negotiated `max_unit_bytes`.
    SizeLimitExceeded,
    /// Fragment sequence number was not contiguous with the unit in progress.
    SequenceMismatch,
    /// Received `END_OF_UNIT` or non-fragmented data in the middle of an incomplete unit.
    UnexpectedPacket,
}

/// Bounded per-stream fragment reassembler (`FRAGMENT` -> `END_OF_UNIT`).
///
/// Overflow immediately clears buffered bytes and returns [`ReassemblyError::SizeLimitExceeded`],
/// guaranteeing constant bounded memory even under hostile fragment streams.
#[derive(Debug)]
pub struct FragmentReassembler {
    max_unit_bytes: usize,
    max_fragments: usize,
    buf: Vec<u8>,
    active_seq: Option<u32>,
    active_stream_id: Option<u32>,
    frag_count: usize,
}

impl FragmentReassembler {
    /// Creates a reassembler capping assembled units at `max_unit_bytes` (clamped to
    /// [`MAX_STREAM_PACKET_BYTES`]) and at most [`MAX_FRAGMENTS_PER_UNIT`] fragments per unit.
    pub fn new(max_unit_bytes: usize) -> Self {
        Self {
            max_unit_bytes: max_unit_bytes.min(MAX_STREAM_PACKET_BYTES),
            max_fragments: MAX_FRAGMENTS_PER_UNIT,
            buf: Vec::new(),
            active_seq: None,
            active_stream_id: None,
            frag_count: 0,
        }
    }

    /// Resets any partial unit in progress and releases buffered heap capacity immediately.
    pub fn reset(&mut self) {
        self.buf = Vec::new();
        self.active_seq = None;
        self.active_stream_id = None;
        self.frag_count = 0;
    }

    /// Current buffered payload bytes in the active partial unit.
    pub fn buffered_len(&self) -> usize {
        self.buf.len()
    }

    /// Current heap capacity of the reassembly buffer.
    pub fn buffered_capacity(&self) -> usize {
        self.buf.capacity()
    }

    /// Feeds one decoded [`StreamData`] packet. Returns `Ok(Some(unit_bytes))` when a complete
    /// unit is ready, `Ok(None)` when waiting for more fragments, or `Err` on protocol/cap error.
    pub fn push(&mut self, pkt: &StreamData) -> Result<Option<Vec<u8>>, ReassemblyError> {
        let is_frag = (pkt.flags & data_flags::FRAGMENT) != 0;
        let is_end = (pkt.flags & data_flags::END_OF_UNIT) != 0;
        let is_key = (pkt.flags & data_flags::KEY) != 0;

        if !is_frag {
            if self.active_seq.is_some() {
                self.reset();
                return Err(ReassemblyError::UnexpectedPacket);
            }
            if pkt.payload.len() > self.max_unit_bytes {
                return Err(ReassemblyError::SizeLimitExceeded);
            }
            if is_end {
                return Ok(Some(pkt.payload.clone()));
            }
            return Err(ReassemblyError::UnexpectedPacket);
        }

        if pkt.payload.is_empty() {
            self.reset();
            return Err(ReassemblyError::UnexpectedPacket);
        }

        match self.active_seq {
            None => {
                if pkt.payload.len() > self.max_unit_bytes {
                    self.reset();
                    return Err(ReassemblyError::SizeLimitExceeded);
                }
                self.buf.extend_from_slice(&pkt.payload);
                self.active_seq = Some(pkt.seq);
                self.active_stream_id = Some(pkt.stream_id);
                self.frag_count = 1;
            }
            Some(prev_seq) => {
                if self.active_stream_id != Some(pkt.stream_id) || is_key {
                    self.reset();
                    return Err(ReassemblyError::UnexpectedPacket);
                }
                if pkt.seq != prev_seq.wrapping_add(1) {
                    self.reset();
                    return Err(ReassemblyError::SequenceMismatch);
                }
                if self.frag_count >= self.max_fragments {
                    self.reset();
                    return Err(ReassemblyError::SizeLimitExceeded);
                }
                let new_len = self
                    .buf
                    .len()
                    .checked_add(pkt.payload.len())
                    .ok_or_else(|| {
                        self.reset();
                        ReassemblyError::SizeLimitExceeded
                    })?;
                if new_len > self.max_unit_bytes {
                    self.reset();
                    return Err(ReassemblyError::SizeLimitExceeded);
                }
                self.buf.extend_from_slice(&pkt.payload);
                self.active_seq = Some(pkt.seq);
                self.frag_count += 1;
            }
        }

        if is_end {
            self.active_seq = None;
            self.active_stream_id = None;
            self.frag_count = 0;
            Ok(Some(std::mem::take(&mut self.buf)))
        } else {
            Ok(None)
        }
    }
}

/// Outcome of pushing a frame into [`StreamBackpressureQueue`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuePushOutcome {
    /// Queued without dropping any frame.
    Enqueued,
    /// Queued after dropping one or more older droppable frames to stay within capacity.
    EnqueuedAfterDrop { dropped: usize },
    /// Incoming droppable frame was dropped because the queue is full of non-droppable items.
    DroppedIncoming,
}

/// Bounded per-viewer stream send queue enforcing constant memory and keyframe-on-demand.
///
/// Old droppable frames are evicted from the front when `max_frames` or `max_bytes` would be
/// exceeded, never allowing unbounded growth. Any drop or explicit [`request_key`](Self::request_key)
/// arms `needs_keyframe` so the producer emits a keyframe on the next frame.
#[derive(Debug)]
pub struct StreamBackpressureQueue<T> {
    max_frames: usize,
    max_bytes: usize,
    queue: VecDeque<(usize, bool, bool, T)>, // (byte_len, droppable, is_key, item)
    queued_bytes: usize,
    credits: Option<u32>,
    needs_keyframe: bool,
    dropped_frames: u64,
    sent_frames: u64,
}

impl<T> StreamBackpressureQueue<T> {
    /// Creates a bounded queue keeping at most `max_frames` items and `max_bytes` payload bytes.
    pub fn new(max_frames: usize, max_bytes: usize) -> Self {
        let max_frames = max_frames.max(1);
        Self {
            max_frames,
            max_bytes: max_bytes.max(1),
            queue: VecDeque::with_capacity(max_frames),
            queued_bytes: 0,
            credits: None,
            needs_keyframe: true,
            dropped_frames: 0,
            sent_frames: 0,
        }
    }

    /// Enables credit-based flow control starting with `initial_credits`.
    #[must_use]
    pub fn with_credits(mut self, initial_credits: u32) -> Self {
        self.credits = Some(initial_credits);
        self
    }

    /// Grants additional send credits (`STREAM_CTRL::Credit`), saturating on overflow.
    pub fn grant_credits(&mut self, delta: u32) {
        if let Some(ref mut c) = self.credits {
            *c = c.saturating_add(delta);
        }
    }

    /// Activates credit-based flow control in place (preserving queued items and counters),
    /// clamping initial credits to `max_credits`.
    pub fn enable_credits(&mut self, initial: u32, max_credits: u32) {
        self.credits = Some(initial.min(max_credits));
    }

    /// Grants additional send credits capped at `max_credits`.
    pub fn grant_credits_capped(&mut self, delta: u32, max_credits: u32) {
        if let Some(ref mut c) = self.credits {
            *c = c.saturating_add(delta).min(max_credits);
        }
    }

    /// Current remaining send credits (`None` when credit gating is inactive).
    pub fn credits(&self) -> Option<u32> {
        self.credits
    }

    /// Marks that the next produced frame must be a keyframe (`STREAM_CTRL::RequestKey`).
    pub fn request_key(&mut self) {
        self.needs_keyframe = true;
    }

    /// Returns `true` if a keyframe is needed (on initial start, after a drop, or on `RequestKey`).
    pub fn needs_keyframe(&self) -> bool {
        self.needs_keyframe
    }

    /// Current number of queued items.
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// Returns `true` when the queue is empty.
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Current total byte weight of queued items.
    pub fn queued_bytes(&self) -> usize {
        self.queued_bytes
    }

    /// Total number of dropped frames over this queue's lifetime.
    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    /// Total number of popped/sent frames over this queue's lifetime.
    pub fn sent_frames(&self) -> u64 {
        self.sent_frames
    }

    /// Pushes an item of `byte_len` bytes, evicting older droppable items to maintain hard bounds.
    /// Neither `max_frames` nor `max_bytes` is ever exceeded, even for non-droppable items.
    pub fn push(&mut self, byte_len: usize, droppable: bool, is_key: bool, item: T) -> QueuePushOutcome {
        if byte_len > self.max_bytes {
            self.dropped_frames += 1;
            self.needs_keyframe = true;
            return QueuePushOutcome::DroppedIncoming;
        }

        let mut dropped = 0usize;
        while self.queue.len() >= self.max_frames
            || self.queued_bytes.saturating_add(byte_len) > self.max_bytes
        {
            if let Some(idx) = self.queue.iter().position(|(_, d, _, _)| *d) {
                if let Some((ev_bytes, _, _, _)) = self.queue.remove(idx) {
                    self.queued_bytes = self.queued_bytes.saturating_sub(ev_bytes);
                    self.dropped_frames += 1;
                    self.needs_keyframe = true;
                    dropped += 1;
                    continue;
                }
            }
            self.dropped_frames += 1;
            self.needs_keyframe = true;
            return QueuePushOutcome::DroppedIncoming;
        }

        self.queued_bytes = self.queued_bytes.saturating_add(byte_len);
        self.queue.push_back((byte_len, droppable, is_key, item));
        if dropped > 0 {
            QueuePushOutcome::EnqueuedAfterDrop { dropped }
        } else {
            QueuePushOutcome::Enqueued
        }
    }

    /// Pops the next ready item if flow-control credits allow (or credits are disabled).
    pub fn pop_ready(&mut self) -> Option<T> {
        if let Some(c) = self.credits {
            if c == 0 {
                return None;
            }
        }
        let (byte_len, _, is_key, item) = self.queue.pop_front()?;
        self.queued_bytes = self.queued_bytes.saturating_sub(byte_len);
        if let Some(ref mut c) = self.credits {
            *c -= 1;
        }
        if is_key {
            self.needs_keyframe = false;
        }
        self.sent_frames += 1;
        Some(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_file_matches_constants() {
        assert!(STREAM_REGISTRY_TXT.contains("kind 1 video"));
        assert!(STREAM_REGISTRY_TXT.contains("codec 1 video image/jpeg"));
        assert!(is_registered_kind(KIND_VIDEO));
        assert!(is_registered_codec(KIND_VIDEO, CODEC_JPEG));
        assert!(!is_registered_codec(KIND_VIDEO, "video/h264"));
        assert!(!is_registered_kind("camera"));
    }

    #[test]
    fn caps_open_data_ctrl_close_round_trip() {
        let caps = StreamPacket::Caps(StreamCaps {
            max_streams: 4,
            entries: vec![StreamCap {
                kind: KIND_VIDEO.into(),
                codecs: vec![CODEC_JPEG.into(), "video/h264".into()],
                max_width: 1280,
                max_height: 720,
                max_fps: 30,
                max_payload_bytes: 1_048_576,
            }],
        });
        let raw = caps.encode().unwrap();
        assert_eq!(raw[0], OP_STREAM_CAPS);
        assert_eq!(StreamPacket::decode(&raw).unwrap(), caps);

        let open = StreamPacket::Open(StreamOpen {
            stream_id: 7,
            kind: KIND_VIDEO.into(),
            codec: CODEC_JPEG.into(),
            target: 42,
            rect: StreamRect::new(2.5, 3.0, 40.0, 18.0),
            flags: open_flags::DROPPABLE | open_flags::ORDERED,
            params: vec![
                StreamParam::Width(400),
                StreamParam::Height(360),
                StreamParam::Fps(24),
                StreamParam::Label("Video demo".into()),
                StreamParam::Clip(StreamRect::new(0.0, 1.0, 80.0, 22.0)),
            ],
        });
        let raw = open.encode().unwrap();
        assert_eq!(raw[0], OP_STREAM_OPEN);
        let decoded = StreamPacket::decode(&raw).unwrap();
        assert_eq!(decoded, open);
        if let StreamPacket::Open(o) = decoded {
            assert_eq!(o.width(), Some(400));
            assert_eq!(o.height(), Some(360));
            assert_eq!(o.fps(), Some(24));
            assert_eq!(o.label(), Some("Video demo"));
            assert_eq!(o.clip(), Some(StreamRect::new(0.0, 1.0, 80.0, 22.0)));
        }

        let data = StreamPacket::Data(StreamData {
            stream_id: 7,
            seq: 19,
            ts_us: 123_456_789,
            flags: data_flags::KEY | data_flags::END_OF_UNIT | data_flags::DROPPABLE,
            payload: vec![0xFF, 0xD8, 0xFF, 0xD9],
        });
        let raw = data.encode().unwrap();
        assert_eq!(raw[0], OP_STREAM_DATA);
        assert_eq!(StreamPacket::decode(&raw).unwrap(), data);

        let ctrl_key = StreamPacket::Ctrl(StreamCtrl::request_key(7));
        assert_eq!(StreamPacket::decode(&ctrl_key.encode().unwrap()).unwrap(), ctrl_key);

        let ctrl_rect = StreamPacket::Ctrl(StreamCtrl::update_rect(
            7,
            StreamRect::new(1.0, 2.0, 20.0, 10.0),
            Some(StreamRect::new(0.0, 2.0, 20.0, 8.0)),
        ));
        assert_eq!(StreamPacket::decode(&ctrl_rect.encode().unwrap()).unwrap(), ctrl_rect);

        let ctrl_credit = StreamPacket::Ctrl(StreamCtrl::credit(7, 4));
        assert_eq!(StreamPacket::decode(&ctrl_credit.encode().unwrap()).unwrap(), ctrl_credit);

        let close = StreamPacket::Close(StreamClose {
            stream_id: 7,
            reason: StreamCloseReason::Normal,
            text: "page navigated".into(),
        });
        let raw = close.encode().unwrap();
        assert_eq!(raw[0], OP_STREAM_CLOSE);
        assert_eq!(StreamPacket::decode(&raw).unwrap(), close);
    }

    #[test]
    fn codec_negotiation_per_client_picks_jpeg_and_clamps_limits() {
        let limits = ServerStreamLimits::default();
        let jpeg_client = StreamCaps {
            max_streams: 99,
            entries: vec![StreamCap {
                kind: KIND_VIDEO.into(),
                codecs: vec!["video/h264".into(), CODEC_JPEG.into()],
                max_width: 4096,
                max_height: 2160,
                max_fps: 60,
                max_payload_bytes: 16 * 1024 * 1024,
            }],
        };
        let neg = jpeg_client.negotiate(KIND_VIDEO, &[CODEC_JPEG], &limits).unwrap();
        assert_eq!(neg.codec, CODEC_JPEG);
        assert_eq!(neg.max_width, HARD_MAX_VIDEO_WIDTH);
        assert_eq!(neg.max_height, HARD_MAX_VIDEO_HEIGHT);
        assert_eq!(neg.max_fps, HARD_MAX_VIDEO_FPS);
        assert_eq!(neg.max_payload_bytes, HARD_MAX_PAYLOAD_BYTES);
        assert_eq!(neg.max_streams, HARD_MAX_STREAMS_PER_CLIENT);

        // Client that only accepts H.264 must NOT be negotiated JPEG.
        let h264_only = StreamCaps {
            max_streams: 2,
            entries: vec![StreamCap {
                kind: KIND_VIDEO.into(),
                codecs: vec!["video/h264".into()],
                max_width: 640,
                max_height: 480,
                max_fps: 30,
                max_payload_bytes: 512 * 1024,
            }],
        };
        assert!(h264_only.negotiate(KIND_VIDEO, &[CODEC_JPEG], &limits).is_none());

        // Zero streams or zero dimensions must be refused.
        let zero_streams = StreamCaps { max_streams: 0, entries: jpeg_client.entries.clone() };
        assert!(zero_streams.negotiate(KIND_VIDEO, &[CODEC_JPEG], &limits).is_none());
    }

    #[test]
    fn decode_rejects_malformed_truncated_trailing_and_non_finite() {
        assert_eq!(StreamPacket::decode(&[]), Err(StreamWireError::Empty));
        assert_eq!(StreamPacket::decode(&[0x4f]), Err(StreamWireError::UnknownOpcode(0x4f)));
        assert_eq!(StreamPacket::decode(&[OP_STREAM_OPEN, 0, 0, 0, 0]), Err(StreamWireError::InvalidStreamId));
        assert_eq!(StreamPacket::decode(&[OP_STREAM_OPEN, 1, 0, 0, 0]), Err(StreamWireError::Truncated));

        // Zero stream_id rejected for OPEN, DATA, CTRL, CLOSE.
        let mut bad_data = StreamPacket::Data(StreamData {
            stream_id: 1,
            seq: 0,
            ts_us: 0,
            flags: data_flags::KEY | data_flags::END_OF_UNIT,
            payload: vec![1, 2, 3],
        })
        .encode()
        .unwrap();
        bad_data[1..5].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(StreamPacket::decode(&bad_data), Err(StreamWireError::InvalidStreamId));

        // Claimed payload length larger than remaining buffer -> Truncated (no OOM allocation).
        let mut huge_len = StreamPacket::Data(StreamData {
            stream_id: 1,
            seq: 0,
            ts_us: 0,
            flags: data_flags::KEY | data_flags::END_OF_UNIT,
            payload: vec![1, 2],
        })
        .encode()
        .unwrap();
        let len_off = huge_len.len() - 6;
        huge_len[len_off..len_off + 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        assert_eq!(StreamPacket::decode(&huge_len), Err(StreamWireError::Truncated));

        // Trailing garbage rejected.
        let mut trailing = StreamPacket::Close(StreamClose {
            stream_id: 1,
            reason: StreamCloseReason::Normal,
            text: "ok".into(),
        })
        .encode()
        .unwrap();
        trailing.push(0x99);
        assert_eq!(StreamPacket::decode(&trailing), Err(StreamWireError::TrailingBytes));

        // Non-finite rect and negative width/height rejected.
        let mut open = StreamPacket::Open(StreamOpen {
            stream_id: 1,
            kind: KIND_VIDEO.into(),
            codec: CODEC_JPEG.into(),
            target: 1,
            rect: StreamRect::new(0.0, 0.0, 10.0, 5.0),
            flags: 0,
            params: vec![],
        })
        .encode()
        .unwrap();
        // Locate `rect.w` (starts 4 bytes after `target`).
        // Header: 1 + 4 + (1+5) + (1+10) + 4 = 26, rect is bytes 26..42; w is 34..38.
        open[34..38].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(StreamPacket::decode(&open), Err(StreamWireError::InvalidRect));
        open[34..38].copy_from_slice(&(-1.0f32).to_le_bytes());
        assert_eq!(StreamPacket::decode(&open), Err(StreamWireError::InvalidRect));

        // Invalid UTF-8 in close text.
        let bad_close = [OP_STREAM_CLOSE, 1, 0, 0, 0, 0, 2, 0xff, 0xfe];
        assert_eq!(StreamPacket::decode(&bad_close), Err(StreamWireError::InvalidUtf8));

        // Unknown flags / ops / close reasons rejected.
        let bad_ctrl = [OP_STREAM_CTRL, 1, 0, 0, 0, 99, 0];
        assert_eq!(StreamPacket::decode(&bad_ctrl), Err(StreamWireError::InvalidCtrlOp(99)));
    }

    #[test]
    fn fragment_reassembly_bounds_memory_on_overflow() {
        let mut r = FragmentReassembler::new(10);
        assert_eq!(
            r.push(&StreamData {
                stream_id: 1,
                seq: 1,
                ts_us: 0,
                flags: data_flags::KEY | data_flags::FRAGMENT,
                payload: vec![1, 2, 3, 4, 5, 6],
            }),
            Ok(None)
        );
        assert_eq!(
            r.push(&StreamData {
                stream_id: 1,
                seq: 2,
                ts_us: 0,
                flags: data_flags::FRAGMENT | data_flags::END_OF_UNIT,
                payload: vec![7, 8, 9, 10, 11], // total 11 > 10
            }),
            Err(ReassemblyError::SizeLimitExceeded)
        );
        // Clean state afterwards: next valid unit succeeds.
        assert_eq!(
            r.push(&StreamData {
                stream_id: 1,
                seq: 3,
                ts_us: 0,
                flags: data_flags::KEY | data_flags::END_OF_UNIT,
                payload: vec![42, 43],
            }),
            Ok(Some(vec![42, 43]))
        );
    }

    #[test]
    fn slow_client_backpressure_queue_keeps_constant_memory_and_requests_keyframe() {
        let mut q = StreamBackpressureQueue::new(2, 1024);
        assert!(q.needs_keyframe());
        assert_eq!(q.push(100, true, true, vec![1u8; 100]), QueuePushOutcome::Enqueued);
        assert_eq!(q.pop_ready().unwrap().len(), 100);
        assert!(!q.needs_keyframe(), "keyframe popped clears flag");

        // Push 10,000 frames without reading: queue never exceeds 2 frames / 200 bytes.
        for i in 0..10_000u32 {
            let outcome = q.push(100, true, false, vec![(i & 0xff) as u8; 100]);
            if i < 2 {
                assert_eq!(outcome, QueuePushOutcome::Enqueued);
            } else {
                assert_eq!(outcome, QueuePushOutcome::EnqueuedAfterDrop { dropped: 1 });
            }
            assert!(q.len() <= 2);
            assert!(q.queued_bytes() <= 200);
        }
        assert_eq!(q.dropped_frames(), 9_998);
        assert!(q.needs_keyframe(), "dropping frames arms keyframe-on-demand");

        // Explicit RequestKey re-arms keyframe flag.
        let mut q2 = StreamBackpressureQueue::new(2, 1024).with_credits(1);
        q2.push(10, true, true, 1u32);
        assert_eq!(q2.pop_ready(), Some(1u32));
        assert!(!q2.needs_keyframe());
        q2.push(10, true, false, 2u32);
        assert_eq!(q2.pop_ready(), None, "0 credits blocks send");
        q2.request_key();
        assert!(q2.needs_keyframe());
        q2.grant_credits(1);
        assert_eq!(q2.pop_ready(), Some(2u32));
    }
}
