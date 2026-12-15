//! The Component Model's canonical ABI for the WIT subset of [`crate::wit`], on a core Wasm module.
//!
//! What a capsule export looks like to the host (this is the real canonical ABI, so a module produced
//! by the standard binding generators fits): a function with at most 16 flat parameters takes them
//! flattened (`string` and `list<T>` are `(ptr, len)`, records are their fields, variants a discriminant
//! plus the joined payload slots); more than 16 and it takes one `i32` pointer to the parameters laid out
//! in memory as a tuple. A result of at most one flat value is returned directly; otherwise the function
//! returns an `i32` pointer to the result in memory. The module exports `memory` and
//! `cabi_realloc(old_ptr, old_size, align, new_size) -> ptr`, which the host calls to place the
//! arguments; an optional `cabi_post_<name>(ptr)` is called after the result was read.
//!
//! Everything read from the capsule's memory is untrusted: bounds, alignment, UTF-8, booleans,
//! discriminants and integer ranges are checked, and every failure is an [`AbiError`] (the capsule
//! failed; the host did not).

use crate::wit::{IntKind, Shape, Ty, Wit};
use std::fmt;

/// Most flat parameter slots before the parameters travel through memory (canonical ABI).
pub const MAX_FLAT_PARAMS: usize = 16;
/// Most flat result slots before the result travels through memory (canonical ABI).
pub const MAX_FLAT_RESULTS: usize = 1;

/// A value of a WIT type, host side.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Bool(bool),
    Int(i128),
    F32(f32),
    F64(f64),
    Str(String),
    List(Vec<Val>),
    Record(Vec<Val>),
    /// Case index and payload (option: 0 none, 1 some; result: 0 ok, 1 err; enum: no payload).
    Variant(u32, Option<Box<Val>>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AbiError(pub String);

impl fmt::Display for AbiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AbiError {}

type R<T> = Result<T, AbiError>;

fn err<T>(msg: impl Into<String>) -> R<T> {
    Err(AbiError(msg.into()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlatTy {
    I32,
    I64,
    F32,
    F64,
}

/// One core Wasm value as raw bits plus its type (so joining variant payloads is a bit copy).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flat {
    pub ty: FlatTy,
    pub bits: u64,
}

impl Flat {
    fn i32(v: u32) -> Flat {
        Flat { ty: FlatTy::I32, bits: u64::from(v) }
    }
}

/// How the host reaches the capsule's memory while lowering (placing arguments).
pub trait Lower {
    /// `cabi_realloc(0, 0, align, size)`: a fresh region of the capsule's memory.
    fn alloc(&mut self, align: u32, size: u32) -> R<u32>;
    fn write(&mut self, ptr: u32, bytes: &[u8]) -> R<()>;
}

/// Lowering and lifting bound to one WIT file.
#[derive(Clone, Copy)]
pub struct Abi<'a> {
    pub wit: &'a Wit,
}

fn align_to(n: u32, a: u32) -> u32 {
    n.div_ceil(a) * a
}

fn disc_size(cases: usize) -> u32 {
    if cases <= 0x100 {
        1
    } else if cases <= 0x1_0000 {
        2
    } else {
        4
    }
}

/// The join of two flat types in a variant (canonical ABI `join`).
fn join(a: FlatTy, b: FlatTy) -> FlatTy {
    if a == b {
        a
    } else if matches!((a, b), (FlatTy::I32, FlatTy::F32) | (FlatTy::F32, FlatTy::I32)) {
        FlatTy::I32
    } else {
        FlatTy::I64
    }
}

impl<'a> Abi<'a> {
    pub fn new(wit: &'a Wit) -> Abi<'a> {
        Abi { wit }
    }

    pub fn align(&self, t: &Ty) -> u32 {
        match self.wit.shape(t) {
            Shape::Bool => 1,
            Shape::Int(k) => k.bytes(),
            Shape::F32 => 4,
            Shape::F64 => 8,
            Shape::Str | Shape::List(_) => 4,
            Shape::Record(fs) => fs.iter().map(|t| self.align(t)).max().unwrap_or(1),
            Shape::Variant(cs) => self.variant_align(&cs),
        }
    }

    fn variant_align(&self, cs: &[Option<&Ty>]) -> u32 {
        let d = disc_size(cs.len());
        cs.iter().flatten().map(|t| self.align(t)).max().unwrap_or(1).max(d)
    }

    pub fn size(&self, t: &Ty) -> u32 {
        match self.wit.shape(t) {
            Shape::Bool => 1,
            Shape::Int(k) => k.bytes(),
            Shape::F32 => 4,
            Shape::F64 => 8,
            Shape::Str | Shape::List(_) => 8,
            Shape::Record(fs) => {
                let mut off = 0;
                for t in &fs {
                    off = align_to(off, self.align(t)) + self.size(t);
                }
                align_to(off, self.align(t))
            }
            Shape::Variant(cs) => {
                let d = disc_size(cs.len());
                let max_align = cs.iter().flatten().map(|t| self.align(t)).max().unwrap_or(1);
                let payload = align_to(d, max_align);
                let max_size = cs.iter().flatten().map(|t| self.size(t)).max().unwrap_or(0);
                align_to(payload + max_size, self.variant_align(&cs))
            }
        }
    }

    /// The flat core types of a type.
    pub fn flatten(&self, t: &Ty) -> Vec<FlatTy> {
        match self.wit.shape(t) {
            Shape::Bool => vec![FlatTy::I32],
            Shape::Int(IntKind::U64 | IntKind::S64) => vec![FlatTy::I64],
            Shape::Int(_) => vec![FlatTy::I32],
            Shape::F32 => vec![FlatTy::F32],
            Shape::F64 => vec![FlatTy::F64],
            Shape::Str | Shape::List(_) => vec![FlatTy::I32, FlatTy::I32],
            Shape::Record(fs) => fs.iter().flat_map(|t| self.flatten(t)).collect(),
            Shape::Variant(cs) => {
                let mut joined: Vec<FlatTy> = Vec::new();
                for t in cs.iter().flatten() {
                    for (i, f) in self.flatten(t).into_iter().enumerate() {
                        if i < joined.len() {
                            joined[i] = join(joined[i], f);
                        } else {
                            joined.push(f);
                        }
                    }
                }
                let mut v = vec![FlatTy::I32];
                v.extend(joined);
                v
            }
        }
    }

    /// Flat types of a parameter list, or `None` when the tuple travels through memory (more than 16).
    pub fn flat_params(&self, params: &[(String, Ty)]) -> Option<Vec<FlatTy>> {
        let v: Vec<FlatTy> = params.iter().flat_map(|(_, t)| self.flatten(t)).collect();
        (v.len() <= MAX_FLAT_PARAMS).then_some(v)
    }

    /// Flat types of a result, or `None` when it is returned through memory (more than one).
    pub fn flat_result(&self, t: &Ty) -> Option<Vec<FlatTy>> {
        let v = self.flatten(t);
        (v.len() <= MAX_FLAT_RESULTS).then_some(v)
    }

    /// Does `v` fit the type `t` (shape, integer ranges, variant cases)? Run before anything touches the capsule,
    /// so a bad argument is the caller's error and never counts as a capsule failure.
    pub fn check_value(&self, t: &Ty, v: &Val) -> R<()> {
        match (self.wit.shape(t), v) {
            (Shape::Bool, Val::Bool(_)) | (Shape::F32, Val::F32(_)) | (Shape::F64, Val::F64(_)) | (Shape::Str, Val::Str(_)) => Ok(()),
            (Shape::Int(k), Val::Int(n)) => check_range(k, *n),
            (Shape::List(et), Val::List(items)) => items.iter().try_for_each(|i| self.check_value(et, i)),
            (Shape::Record(fts), Val::Record(vs)) if fts.len() == vs.len() => fts.iter().zip(vs).try_for_each(|(ft, fv)| self.check_value(ft, fv)),
            (Shape::Variant(cs), Val::Variant(i, payload)) => match (cs.get(*i as usize), payload) {
                (Some(Some(ct)), Some(pv)) => self.check_value(ct, pv),
                (Some(None), None) => Ok(()),
                _ => err("variant payload does not match its case"),
            },
            _ => err("value does not match its WIT type"),
        }
    }

    // ---------------------------------------------------------------- lowering (host -> capsule)

    pub fn lower_flat(&self, l: &mut dyn Lower, t: &Ty, v: &Val, out: &mut Vec<Flat>) -> R<()> {
        match (self.wit.shape(t), v) {
            (Shape::Bool, Val::Bool(b)) => out.push(Flat::i32(u32::from(*b))),
            (Shape::Int(k), Val::Int(n)) => {
                check_range(k, *n)?;
                if k.bytes() == 8 {
                    out.push(Flat { ty: FlatTy::I64, bits: *n as u64 });
                } else {
                    out.push(Flat::i32(*n as u32));
                }
            }
            (Shape::F32, Val::F32(x)) => out.push(Flat { ty: FlatTy::F32, bits: u64::from(x.to_bits()) }),
            (Shape::F64, Val::F64(x)) => out.push(Flat { ty: FlatTy::F64, bits: x.to_bits() }),
            (Shape::Str, Val::Str(s)) => {
                let (p, n) = self.place_bytes(l, s.as_bytes(), 1)?;
                out.push(Flat::i32(p));
                out.push(Flat::i32(n));
            }
            (Shape::List(et), Val::List(items)) => {
                let (p, n) = self.place_list(l, et, items)?;
                out.push(Flat::i32(p));
                out.push(Flat::i32(n));
            }
            (Shape::Record(fts), Val::Record(vs)) if fts.len() == vs.len() => {
                for (ft, fv) in fts.iter().zip(vs) {
                    self.lower_flat(l, ft, fv, out)?;
                }
            }
            (Shape::Variant(cs), Val::Variant(i, payload)) => {
                let case = cs.get(*i as usize).ok_or_else(|| AbiError(format!("variant case {i} out of range")))?;
                out.push(Flat::i32(*i));
                let want = self.flatten(t);
                let mut have = Vec::new();
                match (case, payload) {
                    (Some(ct), Some(pv)) => self.lower_flat(l, ct, pv, &mut have)?,
                    (None, None) => {}
                    _ => return err("variant payload does not match its case"),
                }
                for (j, w) in want.iter().skip(1).enumerate() {
                    match have.get(j) {
                        Some(h) => out.push(coerce_to_joined(*h, *w)),
                        None => out.push(Flat { ty: *w, bits: 0 }),
                    }
                }
            }
            _ => return err("value does not match its WIT type"),
        }
        Ok(())
    }

    fn place_bytes(&self, l: &mut dyn Lower, bytes: &[u8], align: u32) -> R<(u32, u32)> {
        let n = u32::try_from(bytes.len()).map_err(|_| AbiError("value too large".into()))?;
        let p = l.alloc(align, n)?;
        if n > 0 {
            l.write(p, bytes)?;
        }
        Ok((p, n))
    }

    fn place_list(&self, l: &mut dyn Lower, et: &Ty, items: &[Val]) -> R<(u32, u32)> {
        let n = u32::try_from(items.len()).map_err(|_| AbiError("list too long".into()))?;
        let es = self.size(et);
        let total = es.checked_mul(n).ok_or_else(|| AbiError("list too large".into()))?;
        let p = l.alloc(self.align(et), total)?;
        // Build the element image locally first (element payloads allocate through `l` as they are stored).
        let mut image = vec![0u8; total as usize];
        for (i, it) in items.iter().enumerate() {
            self.store_into(l, et, it, &mut image, (i as u32 * es) as usize)?;
        }
        if total > 0 {
            l.write(p, &image)?;
        }
        Ok((p, n))
    }

    /// Write `v` in memory layout at `image[at..]` (nested strings and lists are placed through `l`).
    fn store_into(&self, l: &mut dyn Lower, t: &Ty, v: &Val, image: &mut [u8], at: usize) -> R<()> {
        match (self.wit.shape(t), v) {
            (Shape::Bool, Val::Bool(b)) => image[at] = u8::from(*b),
            (Shape::Int(k), Val::Int(n)) => {
                check_range(k, *n)?;
                let bytes = (*n as u64).to_le_bytes();
                let w = k.bytes() as usize;
                image[at..at + w].copy_from_slice(&bytes[..w]);
            }
            (Shape::F32, Val::F32(x)) => image[at..at + 4].copy_from_slice(&x.to_bits().to_le_bytes()),
            (Shape::F64, Val::F64(x)) => image[at..at + 8].copy_from_slice(&x.to_bits().to_le_bytes()),
            (Shape::Str, Val::Str(s)) => {
                let (p, n) = self.place_bytes(l, s.as_bytes(), 1)?;
                image[at..at + 4].copy_from_slice(&p.to_le_bytes());
                image[at + 4..at + 8].copy_from_slice(&n.to_le_bytes());
            }
            (Shape::List(et), Val::List(items)) => {
                let (p, n) = self.place_list(l, et, items)?;
                image[at..at + 4].copy_from_slice(&p.to_le_bytes());
                image[at + 4..at + 8].copy_from_slice(&n.to_le_bytes());
            }
            (Shape::Record(fts), Val::Record(vs)) if fts.len() == vs.len() => {
                let mut off = 0u32;
                for (ft, fv) in fts.iter().zip(vs) {
                    off = align_to(off, self.align(ft));
                    self.store_into(l, ft, fv, image, at + off as usize)?;
                    off += self.size(ft);
                }
            }
            (Shape::Variant(cs), Val::Variant(i, payload)) => {
                let case = cs.get(*i as usize).ok_or_else(|| AbiError(format!("variant case {i} out of range")))?;
                let d = disc_size(cs.len());
                image[at..at + d as usize].copy_from_slice(&i.to_le_bytes()[..d as usize]);
                let max_align = cs.iter().flatten().map(|t| self.align(t)).max().unwrap_or(1);
                let off = align_to(d, max_align) as usize;
                match (case, payload) {
                    (Some(ct), Some(pv)) => self.store_into(l, ct, pv, image, at + off)?,
                    (None, None) => {}
                    _ => return err("variant payload does not match its case"),
                }
            }
            _ => return err("value does not match its WIT type"),
        }
        Ok(())
    }

    /// Place a parameter tuple in memory (for more than 16 flat parameters) and return its address.
    pub fn store_tuple(&self, l: &mut dyn Lower, tys: &[&Ty], vals: &[Val]) -> R<u32> {
        let mut off = 0u32;
        let mut align = 1u32;
        for t in tys {
            off = align_to(off, self.align(t)) + self.size(t);
            align = align.max(self.align(t));
        }
        let total = align_to(off, align);
        let p = l.alloc(align, total)?;
        let mut image = vec![0u8; total as usize];
        let mut at = 0u32;
        for (t, v) in tys.iter().zip(vals) {
            at = align_to(at, self.align(t));
            self.store_into(l, t, v, &mut image, at as usize)?;
            at += self.size(t);
        }
        if total > 0 {
            l.write(p, &image)?;
        }
        Ok(p)
    }

    // ---------------------------------------------------------------- lifting (capsule -> host)

    pub fn lift_flat(&self, mem: &[u8], t: &Ty, flat: &mut std::slice::Iter<'_, Flat>) -> R<Val> {
        let mut next = |want: FlatTy| -> R<u64> {
            let f = flat.next().ok_or_else(|| AbiError("too few result values".into()))?;
            if f.ty != want {
                return err(format!("result value has type {:?}, expected {want:?}", f.ty));
            }
            Ok(f.bits)
        };
        match self.wit.shape(t) {
            Shape::Bool => match next(FlatTy::I32)? {
                0 => Ok(Val::Bool(false)),
                1 => Ok(Val::Bool(true)),
                n => err(format!("bool is {n}")),
            },
            Shape::Int(k) => {
                if k.bytes() == 8 {
                    let b = next(FlatTy::I64)?;
                    Ok(Val::Int(if k.signed() { i128::from(b as i64) } else { i128::from(b) }))
                } else {
                    let b = next(FlatTy::I32)? as u32;
                    let n = if k.signed() { i128::from(b as i32) } else { i128::from(b) };
                    check_range(k, n).map(|()| Val::Int(n))
                }
            }
            Shape::F32 => Ok(Val::F32(f32::from_bits(next(FlatTy::F32)? as u32))),
            Shape::F64 => Ok(Val::F64(f64::from_bits(next(FlatTy::F64)?))),
            Shape::Str => {
                let p = next(FlatTy::I32)? as u32;
                let n = next(FlatTy::I32)? as u32;
                Ok(Val::Str(self.read_string(mem, p, n)?))
            }
            Shape::List(et) => {
                let p = next(FlatTy::I32)? as u32;
                let n = next(FlatTy::I32)? as u32;
                Ok(Val::List(self.read_list(mem, et, p, n)?))
            }
            Shape::Record(fts) => {
                let mut vs = Vec::with_capacity(fts.len());
                for ft in fts {
                    vs.push(self.lift_flat(mem, ft, flat)?);
                }
                Ok(Val::Record(vs))
            }
            Shape::Variant(cs) => {
                let d = next(FlatTy::I32)? as u32;
                let case = cs.get(d as usize).ok_or_else(|| AbiError(format!("variant case {d} out of range")))?;
                let want = self.flatten(t);
                let joined: Vec<Flat> = want
                    .iter()
                    .skip(1)
                    .map(|w| {
                        flat.next().copied().ok_or_else(|| AbiError("too few result values".into())).and_then(|f| {
                            if f.ty == *w {
                                Ok(f)
                            } else {
                                err(format!("result value has type {:?}, expected {w:?}", f.ty))
                            }
                        })
                    })
                    .collect::<R<_>>()?;
                let payload = match case {
                    Some(ct) => {
                        let need = self.flatten(ct);
                        let narrowed: Vec<Flat> = need.iter().zip(&joined).map(|(n, j)| coerce_from_joined(*j, *n)).collect();
                        let mut it = narrowed.iter();
                        Some(Box::new(self.lift_flat(mem, ct, &mut it)?))
                    }
                    None => None,
                };
                Ok(Val::Variant(d, payload))
            }
        }
    }

    fn read_string(&self, mem: &[u8], p: u32, n: u32) -> R<String> {
        let b = region(mem, p, n, 1)?;
        String::from_utf8(b.to_vec()).map_err(|_| AbiError("string is not valid UTF-8".into()))
    }

    fn read_list(&self, mem: &[u8], et: &Ty, p: u32, n: u32) -> R<Vec<Val>> {
        let es = self.size(et);
        let total = u64::from(es) * u64::from(n);
        if total > mem.len() as u64 {
            return err("list does not fit the capsule's memory");
        }
        // total <= mem.len() <= 4 GiB
        let _ = region(mem, p, total as u32, self.align(et))?;
        let mut out = Vec::with_capacity(n as usize);
        for i in 0..n {
            out.push(self.load(mem, et, p + i * es)?);
        }
        Ok(out)
    }

    /// Read a value in memory layout at `at`.
    pub fn load(&self, mem: &[u8], t: &Ty, at: u32) -> R<Val> {
        let sz = self.size(t);
        let b = region(mem, at, sz, self.align(t))?;
        match self.wit.shape(t) {
            Shape::Bool => match b[0] {
                0 => Ok(Val::Bool(false)),
                1 => Ok(Val::Bool(true)),
                n => err(format!("bool is {n}")),
            },
            Shape::Int(k) => {
                let mut buf = [0u8; 8];
                buf[..b.len()].copy_from_slice(b);
                let u = u64::from_le_bytes(buf);
                let n = if k.signed() {
                    let shift = 64 - k.bytes() * 8;
                    i128::from(((u << shift) as i64) >> shift)
                } else {
                    i128::from(u)
                };
                Ok(Val::Int(n))
            }
            Shape::F32 => Ok(Val::F32(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))),
            Shape::F64 => Ok(Val::F64(f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))),
            Shape::Str => {
                let p = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                let n = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
                Ok(Val::Str(self.read_string(mem, p, n)?))
            }
            Shape::List(et) => {
                let p = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                let n = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
                Ok(Val::List(self.read_list(mem, et, p, n)?))
            }
            Shape::Record(fts) => {
                let mut off = 0u32;
                let mut vs = Vec::with_capacity(fts.len());
                for ft in fts {
                    off = align_to(off, self.align(ft));
                    vs.push(self.load(mem, ft, at + off)?);
                    off += self.size(ft);
                }
                Ok(Val::Record(vs))
            }
            Shape::Variant(cs) => {
                let d = disc_size(cs.len());
                let mut buf = [0u8; 4];
                buf[..d as usize].copy_from_slice(&b[..d as usize]);
                let i = u32::from_le_bytes(buf);
                let case = cs.get(i as usize).ok_or_else(|| AbiError(format!("variant case {i} out of range")))?;
                let max_align = cs.iter().flatten().map(|t| self.align(t)).max().unwrap_or(1);
                let off = align_to(d, max_align);
                let payload = match case {
                    Some(ct) => Some(Box::new(self.load(mem, ct, at + off)?)),
                    None => None,
                };
                Ok(Val::Variant(i, payload))
            }
        }
    }
}

fn region(mem: &[u8], p: u32, n: u32, align: u32) -> R<&[u8]> {
    if align > 1 && p % align != 0 {
        return err(format!("pointer {p} is not aligned to {align}"));
    }
    let end = u64::from(p) + u64::from(n);
    if end > mem.len() as u64 {
        return err(format!("region ({p}, {n}) is outside the capsule's memory"));
    }
    Ok(&mem[p as usize..end as usize])
}

fn check_range(k: IntKind, n: i128) -> R<()> {
    let (lo, hi) = k.range();
    if n < lo || n > hi {
        return err(format!("{n} is outside the range of {k:?}"));
    }
    Ok(())
}

/// Make a flat value fit the joined slot type `want` (canonical ABI, lowering a variant payload).
fn coerce_to_joined(have: Flat, want: FlatTy) -> Flat {
    // I32 and F32 slots hold 32 bits, I64 and F64 slots 64; `bits` already holds the right pattern, zero-extended.
    Flat { ty: want, bits: have.bits }
}

/// Narrow a joined slot back to the case's own type (canonical ABI, lifting a variant payload).
fn coerce_from_joined(joined: Flat, want: FlatTy) -> Flat {
    let bits = match want {
        FlatTy::I32 | FlatTy::F32 => joined.bits & 0xFFFF_FFFF,
        FlatTy::I64 | FlatTy::F64 => joined.bits,
    };
    Flat { ty: want, bits }
}
