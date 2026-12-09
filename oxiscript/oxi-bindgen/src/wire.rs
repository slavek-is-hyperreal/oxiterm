//! Compact little-endian wire serialization shared with generated `.oxs` cursors.

use alloc::string::String;
use alloc::vec::Vec;

pub struct WireWriter {
    buf: Vec<u8>,
}

impl WireWriter {
    #[inline]
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    #[inline]
    pub fn finish(self) -> Vec<u8> {
        self.buf
    }

    #[inline]
    pub fn write_bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }

    #[inline]
    pub fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    #[inline]
    pub fn write_i8(&mut self, v: i8) {
        self.buf.push(v as u8);
    }

    #[inline]
    pub fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn write_f32(&mut self, v: f32) {
        self.write_u32(v.to_bits());
    }

    #[inline]
    pub fn write_f64(&mut self, v: f64) {
        self.write_u64(v.to_bits());
    }

    #[inline]
    pub fn write_bytes(&mut self, b: &[u8]) {
        let len = u32::try_from(b.len()).expect("oxi-bindgen: byte slice overflows u32 wire length");
        self.write_u32(len);
        self.buf.extend_from_slice(b);
    }

    #[inline]
    pub fn write_str(&mut self, s: &str) {
        self.write_bytes(s.as_bytes());
    }
}

impl Default for WireWriter {
    fn default() -> Self {
        Self::new()
    }
}

pub struct WireReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> WireReader<'a> {
    #[inline]
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn take(&mut self, n: usize) -> &'a [u8] {
        let end = self.pos.checked_add(n).expect("oxi-bindgen: wire offset overflow");
        if end > self.bytes.len() {
            panic!("oxi-bindgen: truncated wire buffer");
        }
        let s = &self.bytes[self.pos..end];
        self.pos = end;
        s
    }

    #[inline]
    pub fn read_u8(&mut self) -> u8 {
        self.take(1)[0]
    }

    #[inline]
    pub fn read_i8(&mut self) -> i8 {
        self.read_u8() as i8
    }

    #[inline]
    pub fn read_bool(&mut self) -> bool {
        self.read_u8() != 0
    }

    #[inline]
    pub fn read_u16(&mut self) -> u16 {
        let b: [u8; 2] = self.take(2).try_into().expect("2 bytes");
        u16::from_le_bytes(b)
    }

    #[inline]
    pub fn read_i16(&mut self) -> i16 {
        let b: [u8; 2] = self.take(2).try_into().expect("2 bytes");
        i16::from_le_bytes(b)
    }

    #[inline]
    pub fn read_u32(&mut self) -> u32 {
        let b: [u8; 4] = self.take(4).try_into().expect("4 bytes");
        u32::from_le_bytes(b)
    }

    #[inline]
    pub fn read_i32(&mut self) -> i32 {
        let b: [u8; 4] = self.take(4).try_into().expect("4 bytes");
        i32::from_le_bytes(b)
    }

    #[inline]
    pub fn read_u64(&mut self) -> u64 {
        let b: [u8; 8] = self.take(8).try_into().expect("8 bytes");
        u64::from_le_bytes(b)
    }

    #[inline]
    pub fn read_i64(&mut self) -> i64 {
        let b: [u8; 8] = self.take(8).try_into().expect("8 bytes");
        i64::from_le_bytes(b)
    }

    #[inline]
    pub fn read_f32(&mut self) -> f32 {
        f32::from_bits(self.read_u32())
    }

    #[inline]
    pub fn read_f64(&mut self) -> f64 {
        f64::from_bits(self.read_u64())
    }

    #[inline]
    pub fn read_bytes(&mut self) -> &'a [u8] {
        let len = self.read_u32() as usize;
        self.take(len)
    }

    #[inline]
    pub fn read_str(&mut self) -> &'a str {
        let b = self.read_bytes();
        core::str::from_utf8(b).expect("oxi-bindgen: invalid UTF-8 on wire")
    }
}

/// Wire serialization trait implemented automatically for `#[oxi::export]` structs.
pub trait OxiWire: Sized {
    fn write_wire(&self, w: &mut WireWriter);
    fn read_wire(r: &mut WireReader<'_>) -> Self;
}

impl OxiWire for bool {
    #[inline]
    fn write_wire(&self, w: &mut WireWriter) { w.write_bool(*self); }
    #[inline]
    fn read_wire(r: &mut WireReader<'_>) -> Self { r.read_bool() }
}
impl OxiWire for i8 {
    #[inline]
    fn write_wire(&self, w: &mut WireWriter) { w.write_i8(*self); }
    #[inline]
    fn read_wire(r: &mut WireReader<'_>) -> Self { r.read_i8() }
}
impl OxiWire for u8 {
    #[inline]
    fn write_wire(&self, w: &mut WireWriter) { w.write_u8(*self); }
    #[inline]
    fn read_wire(r: &mut WireReader<'_>) -> Self { r.read_u8() }
}
impl OxiWire for i16 {
    #[inline]
    fn write_wire(&self, w: &mut WireWriter) { w.write_i16(*self); }
    #[inline]
    fn read_wire(r: &mut WireReader<'_>) -> Self { r.read_i16() }
}
impl OxiWire for u16 {
    #[inline]
    fn write_wire(&self, w: &mut WireWriter) { w.write_u16(*self); }
    #[inline]
    fn read_wire(r: &mut WireReader<'_>) -> Self { r.read_u16() }
}
impl OxiWire for i32 {
    #[inline]
    fn write_wire(&self, w: &mut WireWriter) { w.write_i32(*self); }
    #[inline]
    fn read_wire(r: &mut WireReader<'_>) -> Self { r.read_i32() }
}
impl OxiWire for u32 {
    #[inline]
    fn write_wire(&self, w: &mut WireWriter) { w.write_u32(*self); }
    #[inline]
    fn read_wire(r: &mut WireReader<'_>) -> Self { r.read_u32() }
}
impl OxiWire for i64 {
    #[inline]
    fn write_wire(&self, w: &mut WireWriter) { w.write_i64(*self); }
    #[inline]
    fn read_wire(r: &mut WireReader<'_>) -> Self { r.read_i64() }
}
impl OxiWire for u64 {
    #[inline]
    fn write_wire(&self, w: &mut WireWriter) { w.write_u64(*self); }
    #[inline]
    fn read_wire(r: &mut WireReader<'_>) -> Self { r.read_u64() }
}
impl OxiWire for f32 {
    #[inline]
    fn write_wire(&self, w: &mut WireWriter) { w.write_f32(*self); }
    #[inline]
    fn read_wire(r: &mut WireReader<'_>) -> Self { r.read_f32() }
}
impl OxiWire for f64 {
    #[inline]
    fn write_wire(&self, w: &mut WireWriter) { w.write_f64(*self); }
    #[inline]
    fn read_wire(r: &mut WireReader<'_>) -> Self { r.read_f64() }
}
impl OxiWire for String {
    #[inline]
    fn write_wire(&self, w: &mut WireWriter) { w.write_str(self); }
    #[inline]
    fn read_wire(r: &mut WireReader<'_>) -> Self { String::from(r.read_str()) }
}

impl<T: OxiWire> OxiWire for Option<T> {
    fn write_wire(&self, w: &mut WireWriter) {
        match self {
            None => w.write_u8(0),
            Some(v) => {
                w.write_u8(1);
                v.write_wire(w);
            }
        }
    }

    fn read_wire(r: &mut WireReader<'_>) -> Self {
        if r.read_u8() == 0 {
            None
        } else {
            Some(T::read_wire(r))
        }
    }
}

impl<T: OxiWire> OxiWire for Vec<T> {
    fn write_wire(&self, w: &mut WireWriter) {
        let len = u32::try_from(self.len()).expect("oxi-bindgen: vec length overflows u32");
        w.write_u32(len);
        for item in self {
            item.write_wire(w);
        }
    }

    fn read_wire(r: &mut WireReader<'_>) -> Self {
        let n = r.read_u32() as usize;
        let mut out = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            out.push(T::read_wire(r));
        }
        out
    }
}
