//! The byte format between an OxiScript program and the capsule host (both directions), driven by the
//! WIT type. The generated OxiScript binding writes and reads exactly this; the host never trusts it.
//!
//! * `bool`: one byte, 0 or 1. Integers: little-endian, the width of the type (`s8` one byte, ...).
//!   `f32`/`f64`: the IEEE bits, little-endian.
//! * `string`: `u32` byte length, then UTF-8. `list<T>`: `u32` element count, then the elements.
//! * `record`: the fields in declaration order, no padding. `variant`, `enum`, `option` (0 none, 1 some)
//!   and `result` (0 ok, 1 err): a `u32` case index, then the payload when the case has one.
//!
//! One call carries all parameters as one record (the arguments in order); the result is one value.

use crate::abi::{AbiError, Val};
use crate::wit::{Shape, Ty, Wit};

fn err<T>(m: impl Into<String>) -> Result<T, AbiError> {
    Err(AbiError(m.into()))
}

pub fn encode(wit: &Wit, t: &Ty, v: &Val, out: &mut Vec<u8>) -> Result<(), AbiError> {
    match (wit.shape(t), v) {
        (Shape::Bool, Val::Bool(b)) => out.push(u8::from(*b)),
        (Shape::Int(k), Val::Int(n)) => {
            let w = k.bytes() as usize;
            out.extend_from_slice(&(*n as u64).to_le_bytes()[..w]);
        }
        (Shape::F32, Val::F32(x)) => out.extend_from_slice(&x.to_bits().to_le_bytes()),
        (Shape::F64, Val::F64(x)) => out.extend_from_slice(&x.to_bits().to_le_bytes()),
        (Shape::Str, Val::Str(s)) => {
            out.extend_from_slice(&u32::try_from(s.len()).map_err(|_| AbiError("string too long".into()))?.to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        (Shape::List(et), Val::List(items)) => {
            out.extend_from_slice(&u32::try_from(items.len()).map_err(|_| AbiError("list too long".into()))?.to_le_bytes());
            for it in items {
                encode(wit, et, it, out)?;
            }
        }
        (Shape::Record(fts), Val::Record(vs)) if fts.len() == vs.len() => {
            for (ft, fv) in fts.iter().zip(vs) {
                encode(wit, ft, fv, out)?;
            }
        }
        (Shape::Variant(cs), Val::Variant(i, payload)) => {
            let case = cs.get(*i as usize).ok_or_else(|| AbiError(format!("variant case {i} out of range")))?;
            out.extend_from_slice(&i.to_le_bytes());
            match (case, payload) {
                (Some(ct), Some(pv)) => encode(wit, ct, pv, out)?,
                (None, None) => {}
                _ => return err("variant payload does not match its case"),
            }
        }
        _ => return err("value does not match its WIT type"),
    }
    Ok(())
}

struct Rd<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], AbiError> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.b.len());
        let Some(end) = end else {
            return err("the argument bytes end too early");
        };
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u32(&mut self) -> Result<u32, AbiError> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
}

fn decode_at(wit: &Wit, t: &Ty, r: &mut Rd<'_>, depth: usize) -> Result<Val, AbiError> {
    if depth > 64 {
        return err("argument nesting is too deep");
    }
    match wit.shape(t) {
        Shape::Bool => match r.take(1)?[0] {
            0 => Ok(Val::Bool(false)),
            1 => Ok(Val::Bool(true)),
            n => err(format!("bool byte is {n}")),
        },
        Shape::Int(k) => {
            let w = k.bytes() as usize;
            let mut buf = [0u8; 8];
            buf[..w].copy_from_slice(r.take(w)?);
            let u = u64::from_le_bytes(buf);
            Ok(Val::Int(if k.signed() {
                let shift = 64 - 8 * w as u32;
                i128::from(((u << shift) as i64) >> shift)
            } else {
                i128::from(u)
            }))
        }
        Shape::F32 => {
            let s = r.take(4)?;
            Ok(Val::F32(f32::from_le_bytes([s[0], s[1], s[2], s[3]])))
        }
        Shape::F64 => {
            let s = r.take(8)?;
            Ok(Val::F64(f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]])))
        }
        Shape::Str => {
            let n = r.u32()? as usize;
            let s = r.take(n)?;
            String::from_utf8(s.to_vec()).map(Val::Str).map_err(|_| AbiError("string is not valid UTF-8".into()))
        }
        Shape::List(et) => {
            let n = r.u32()? as usize;
            // every element takes at least one byte on the wire, so the count is bounded by what is left
            if n > r.b.len() - r.at {
                return err("list count exceeds the argument bytes");
            }
            let mut items = Vec::with_capacity(n);
            for _ in 0..n {
                items.push(decode_at(wit, et, r, depth + 1)?);
            }
            Ok(Val::List(items))
        }
        Shape::Record(fts) => {
            let mut vs = Vec::with_capacity(fts.len());
            for ft in fts {
                vs.push(decode_at(wit, ft, r, depth + 1)?);
            }
            Ok(Val::Record(vs))
        }
        Shape::Variant(cs) => {
            let i = r.u32()?;
            let case = cs.get(i as usize).ok_or_else(|| AbiError(format!("variant case {i} out of range")))?;
            let payload = match case {
                Some(ct) => Some(Box::new(decode_at(wit, ct, r, depth + 1)?)),
                None => None,
            };
            Ok(Val::Variant(i, payload))
        }
    }
}

/// Decode one value of type `t`; the whole input must be used.
pub fn decode(wit: &Wit, t: &Ty, bytes: &[u8]) -> Result<Val, AbiError> {
    let mut r = Rd { b: bytes, at: 0 };
    let v = decode_at(wit, t, &mut r, 0)?;
    if r.at != bytes.len() {
        return err("the argument bytes have trailing data");
    }
    Ok(v)
}

/// Decode the arguments of a call: the parameter values in order.
pub fn decode_args(wit: &Wit, params: &[(String, Ty)], bytes: &[u8]) -> Result<Vec<Val>, AbiError> {
    let mut r = Rd { b: bytes, at: 0 };
    let mut vs = Vec::with_capacity(params.len());
    for (_, t) in params {
        vs.push(decode_at(wit, t, &mut r, 0)?);
    }
    if r.at != bytes.len() {
        return err("the argument bytes have trailing data");
    }
    Ok(vs)
}
