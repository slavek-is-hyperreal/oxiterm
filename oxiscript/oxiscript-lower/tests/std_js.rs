//! End-to-end tests, ECMAScript specification case tables, independent Rust reference
//! differential checks, hostile input tests, and fuel linearity tests for `std/js`.
//!
//! References: ECMAScript Language Specification (ECMA-262):
//! - 12.2 White Space & 12.3 Line Terminators
//! - 22.1.3.31 String.prototype.trim() / TrimString
//! - 6.1.6.1.20 Number::toString(x, 10) & 21.1.3.30 Number.prototype.toString()
//! - 7.1.4.1 StringToNumber(str) & 7.1.4.1.1 StringNumericLiteral
//! - 19.2.5 parseInt(string, radix)
//! - 19.2.4 parseFloat(string)
//! - 21.3.2.28 Math.round(x)
//! - 6.1.6.1.6 Number::remainder(x, y)
#![allow(clippy::pedantic)]

mod common;
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

use common::{run_log, Prog};
use oxiscript_runtime::{Limits, Value};

// =============================================================================
// Independent Rust reference implementations (no shared code with std/js.oxs)
// =============================================================================

/// ECMA-262 12.2 WhiteSpace + 12.3 LineTerminator (25 code points total).
/// Note: U+180E (Mongolian Vowel Separator) was removed from Zs in Unicode 6.3 / ES6.
fn ref_is_js_space_cp(cp: u32) -> bool {
    matches!(
        cp,
        0x0009..=0x000D
            | 0x0020
            | 0x00A0
            | 0x1680
            | 0x2000..=0x200A
            | 0x2028
            | 0x2029
            | 0x202F
            | 0x205F
            | 0x3000
            | 0xFEFF
    )
}

fn ref_is_js_space_char(c: char) -> bool {
    ref_is_js_space_cp(c as u32)
}

/// ECMA-262 22.1.3.31 String.prototype.trim()
fn ref_trim_js(s: &str) -> &str {
    s.trim_matches(ref_is_js_space_char)
}

fn ref_trim_js_start(s: &str) -> &str {
    s.trim_start_matches(ref_is_js_space_char)
}

fn ref_trim_js_end(s: &str) -> &str {
    s.trim_end_matches(ref_is_js_space_char)
}

// -----------------------------------------------------------------------------
// Minimal BigUint (base 2^32 limbs, little-endian) for independent Dragon4 &
// base-2/8/16 StringToNumber reference.
// -----------------------------------------------------------------------------

#[derive(Clone, Eq, PartialEq)]
struct Big(Vec<u32>);

impl Big {
    fn from_u64(v: u64) -> Self {
        let mut d = Vec::new();
        if v != 0 {
            d.push((v & 0xffff_ffff) as u32);
            let hi = (v >> 32) as u32;
            if hi != 0 {
                d.push(hi);
            }
        }
        Self(d)
    }

    fn norm(&mut self) {
        while self.0.last() == Some(&0) {
            self.0.pop();
        }
    }

    fn is_zero(&self) -> bool {
        self.0.is_empty()
    }

    fn cmp_big(&self, other: &Self) -> std::cmp::Ordering {
        if self.0.len() != other.0.len() {
            return self.0.len().cmp(&other.0.len());
        }
        for (a, b) in self.0.iter().rev().zip(other.0.iter().rev()) {
            if a != b {
                return a.cmp(b);
            }
        }
        std::cmp::Ordering::Equal
    }

    fn add_big(&self, other: &Self) -> Self {
        let n = self.0.len().max(other.0.len());
        let mut out = Vec::with_capacity(n + 1);
        let mut carry = 0u64;
        for i in 0..n {
            let a = self.0.get(i).copied().unwrap_or(0) as u64;
            let b = other.0.get(i).copied().unwrap_or(0) as u64;
            let s = a + b + carry;
            out.push((s & 0xffff_ffff) as u32);
            carry = s >> 32;
        }
        if carry > 0 {
            out.push(carry as u32);
        }
        let mut res = Self(out);
        res.norm();
        res
    }

    fn sub_big(&self, other: &Self) -> Self {
        let mut out = Vec::with_capacity(self.0.len());
        let mut borrow = 0i64;
        for (i, &limb) in self.0.iter().enumerate() {
            let a = limb as i64;
            let b = other.0.get(i).copied().unwrap_or(0) as i64;
            let d = a - b - borrow;
            if d < 0 {
                out.push((d + (1i64 << 32)) as u32);
                borrow = 1;
            } else {
                out.push(d as u32);
                borrow = 0;
            }
        }
        debug_assert_eq!(borrow, 0);
        let mut res = Self(out);
        res.norm();
        res
    }

    fn mul_u32(&self, m: u32) -> Self {
        if self.is_zero() || m == 0 {
            return Self(Vec::new());
        }
        let mut out = Vec::with_capacity(self.0.len() + 1);
        let mut carry = 0u64;
        let m64 = m as u64;
        for &x in &self.0 {
            let p = (x as u64) * m64 + carry;
            out.push((p & 0xffff_ffff) as u32);
            carry = p >> 32;
        }
        if carry > 0 {
            out.push(carry as u32);
        }
        Self(out)
    }

    fn shl_bits(&self, bits: usize) -> Self {
        if self.is_zero() || bits == 0 {
            return self.clone();
        }
        let words = bits / 32;
        let rem = bits % 32;
        let mut out = vec![0u32; words];
        if rem == 0 {
            out.extend_from_slice(&self.0);
        } else {
            let mut carry = 0u32;
            for &x in &self.0 {
                out.push((x << rem) | carry);
                carry = x >> (32 - rem);
            }
            if carry != 0 {
                out.push(carry);
            }
        }
        Self(out)
    }

    fn mul_pow10(&self, p: u32) -> Self {
        let mut res = self.clone();
        let mut rem = p;
        while rem >= 9 {
            res = res.mul_u32(1_000_000_000);
            rem -= 9;
        }
        if rem > 0 {
            res = res.mul_u32(10u32.pow(rem));
        }
        res
    }

    /// Returns `(digit, remainder)` for `self / other` when `0 <= self / other < 10`.
    fn small_div_mod(&self, denom: &Self) -> (u8, Self) {
        let mut rem = self.clone();
        let mut q = 0u8;
        while rem.cmp_big(denom) != std::cmp::Ordering::Less {
            rem = rem.sub_big(denom);
            q += 1;
        }
        (q, rem)
    }
}

/// Independent Burger & Dybvig (1996) Dragon4 shortest-decimal + ECMA-262 6.1.6.1.20
/// Number::toString(x, 10) formatter. Completely independent of Rust `core::fmt`.
fn ref_to_js_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_string();
    }
    if x == 0.0 {
        // ECMA-262 6.1.6.1.20 step 2: +0 and -0 both yield "0".
        return "0".to_string();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() {
            "-Infinity".to_string()
        } else {
            "Infinity".to_string()
        };
    }
    let neg = x.is_sign_negative();
    let bits = x.abs().to_bits();
    let raw_exp = ((bits >> 52) & 0x7ff) as i32;
    let raw_mant = bits & 0x000f_ffff_ffff_ffff;
    let (mant, exp2) = if raw_exp == 0 {
        (raw_mant, -1074)
    } else {
        (raw_mant | (1u64 << 52), raw_exp - 1075)
    };
    let even = (mant & 1) == 0;
    let unequal_margins = raw_exp > 1 && raw_mant == 0;

    let (mut r, mut s, mut m_plus, mut m_minus) = if exp2 >= 0 {
        let e = exp2 as usize;
        if unequal_margins {
            (
                Big::from_u64(mant).shl_bits(e + 2),
                Big::from_u64(4),
                Big::from_u64(1).shl_bits(e + 1),
                Big::from_u64(1).shl_bits(e),
            )
        } else {
            (
                Big::from_u64(mant).shl_bits(e + 1),
                Big::from_u64(2),
                Big::from_u64(1).shl_bits(e),
                Big::from_u64(1).shl_bits(e),
            )
        }
    } else {
        let e = (-exp2) as usize;
        if unequal_margins {
            (
                Big::from_u64(mant).shl_bits(2),
                Big::from_u64(1).shl_bits(e + 2),
                Big::from_u64(2),
                Big::from_u64(1),
            )
        } else {
            (
                Big::from_u64(mant).shl_bits(1),
                Big::from_u64(1).shl_bits(e + 1),
                Big::from_u64(1),
                Big::from_u64(1),
            )
        }
    };

    // Estimate k = ceil(log10(x)) and scale to bring (r + m_plus) / s into [0.1, 1).
    let k_est = x.abs().log10().ceil() as i32;
    if k_est >= 0 {
        s = s.mul_pow10(k_est as u32);
    } else {
        let p = (-k_est) as u32;
        r = r.mul_pow10(p);
        m_plus = m_plus.mul_pow10(p);
        m_minus = m_minus.mul_pow10(p);
    }
    let mut n = k_est;
    let cmp_hi = |sum: &Big, den: &Big| -> bool {
        if even {
            sum.cmp_big(den) != std::cmp::Ordering::Less
        } else {
            sum.cmp_big(den) == std::cmp::Ordering::Greater
        }
    };
    while cmp_hi(&r.add_big(&m_plus), &s) {
        s = s.mul_u32(10);
        n += 1;
    }
    let cmp_lo = |ten_sum: &Big, den: &Big| -> bool {
        if even {
            ten_sum.cmp_big(den) == std::cmp::Ordering::Less
        } else {
            ten_sum.cmp_big(den) != std::cmp::Ordering::Greater
        }
    };
    while cmp_lo(&r.add_big(&m_plus).mul_u32(10), &s) {
        r = r.mul_u32(10);
        m_plus = m_plus.mul_u32(10);
        m_minus = m_minus.mul_u32(10);
        n -= 1;
    }

    let mut digits = String::new();
    loop {
        r = r.mul_u32(10);
        m_plus = m_plus.mul_u32(10);
        m_minus = m_minus.mul_u32(10);
        let (d, rem) = r.small_div_mod(&s);
        r = rem;
        let tc1 = if even {
            r.cmp_big(&m_minus) != std::cmp::Ordering::Greater
        } else {
            r.cmp_big(&m_minus) == std::cmp::Ordering::Less
        };
        let tc2 = if even {
            r.add_big(&m_plus).cmp_big(&s) != std::cmp::Ordering::Less
        } else {
            r.add_big(&m_plus).cmp_big(&s) == std::cmp::Ordering::Greater
        };
        match (tc1, tc2) {
            (false, false) => digits.push((b'0' + d) as char),
            (true, false) => {
                digits.push((b'0' + d) as char);
                break;
            }
            (false, true) => {
                digits.push((b'0' + d + 1) as char);
                break;
            }
            (true, true) => {
                let r2 = r.mul_u32(2);
                let out_d = match r2.cmp_big(&s) {
                    std::cmp::Ordering::Less => d,
                    std::cmp::Ordering::Greater => d + 1,
                    std::cmp::Ordering::Equal => {
                        if d % 2 == 0 {
                            d
                        } else {
                            d + 1
                        }
                    }
                };
                digits.push((b'0' + out_d) as char);
                break;
            }
        }
    }

    // ECMA-262 6.1.6.1.20 steps 6-10
    let k = digits.len() as i32;
    let mut out = if neg { "-".to_string() } else { String::new() };
    if k <= n && n <= 21 {
        out.push_str(&digits);
        for _ in 0..(n - k) {
            out.push('0');
        }
    } else if 0 < n && n <= 21 {
        let nu = n as usize;
        out.push_str(&digits[..nu]);
        out.push('.');
        out.push_str(&digits[nu..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        for _ in 0..(-n) {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        if k == 1 {
            out.push_str(&digits);
        } else {
            out.push_str(&digits[..1]);
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        let exp = n - 1;
        if exp >= 0 {
            out.push('+');
            out.push_str(&exp.to_string());
        } else {
            out.push_str(&exp.to_string());
        }
    }
    out
}

/// ECMA-262 7.1.4.1 StringToNumber(str)
fn ref_js_number(s: &str) -> f64 {
    let t = ref_trim_js(s);
    if t.is_empty() {
        return 0.0;
    }
    if t == "Infinity" || t == "+Infinity" {
        return f64::INFINITY;
    }
    if t == "-Infinity" {
        return f64::NEG_INFINITY;
    }
    if let Some((radix, rest)) = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .map(|r| (16u32, r))
        .or_else(|| {
            t.strip_prefix("0o")
                .or_else(|| t.strip_prefix("0O"))
                .map(|r| (8u32, r))
        })
        .or_else(|| {
            t.strip_prefix("0b")
                .or_else(|| t.strip_prefix("0B"))
                .map(|r| (2u32, r))
        })
    {
        if rest.is_empty() {
            return f64::NAN;
        }
        let mut val = Big::from_u64(0);
        for &b in rest.as_bytes() {
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u32,
                b'a'..=b'f' => (b - b'a') as u32 + 10,
                b'A'..=b'F' => (b - b'A') as u32 + 10,
                _ => return f64::NAN,
            };
            if d >= radix {
                return f64::NAN;
            }
            // Cap Big growth well past f64::MAX (~1024 bits) while still checking all digits.
            if val.0.len() <= 40 {
                val = val.mul_u32(radix).add_big(&Big::from_u64(d as u64));
            }
        }
        if val.is_zero() {
            return 0.0;
        }
        let bit_len = (val.0.len() - 1) * 32 + (32 - val.0.last().unwrap().leading_zeros() as usize);
        if bit_len > 1024 {
            return f64::INFINITY;
        }
        // Extract exact top bits from Big and round to nearest even.
        let top_word = val.0.last().unwrap();
        let top_bits = 32 - top_word.leading_zeros() as usize;
        let mut top: u128 = 0;
        let mut collected = 0usize;
        for &w in val.0.iter().rev() {
            if collected == 0 {
                top = w as u128;
                collected = top_bits;
            } else if collected < 64 {
                top = (top << 32) | (w as u128);
                collected += 32;
            } else {
                break;
            }
        }
        let low_words = val.0.len().saturating_sub(if collected > top_bits {
            1 + (collected - top_bits) / 32
        } else {
            1
        });
        let sticky_words = val.0[..low_words].iter().any(|&w| w != 0);
        if bit_len <= 53 {
            return top as f64;
        }
        let shift = collected - 53;
        let mut sig = (top >> shift) as u64;
        let half = 1u128 << (shift - 1);
        let rem = top & ((1u128 << shift) - 1);
        if rem > half || (rem == half && (sticky_words || (sig & 1) != 0)) {
            sig += 1;
        }
        let mut exp2 = bit_len - 1;
        if sig == (1u64 << 53) {
            sig >>= 1;
            exp2 += 1;
        }
        if exp2 >= 1024 {
            return f64::INFINITY;
        }
        return f64::from_bits((((exp2 as u64) + 1023) << 52) | (sig & 0x000f_ffff_ffff_ffff));
    }

    // Strict StrDecimalLiteral validation before delegating to Rust's str::parse::<f64>.
    let bytes = t.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut seen_digit = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        seen_digit = true;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            seen_digit = true;
            i += 1;
        }
    }
    if !seen_digit {
        return f64::NAN;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let mut exp_digits = false;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            exp_digits = true;
            i += 1;
        }
        if !exp_digits {
            return f64::NAN;
        }
    }
    if i != bytes.len() {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// ECMA-262 19.2.5 parseInt(string, radix) adapted to `Option<i64>` (`null` on invalid/overflow).
fn ref_parse_int_prefix(s: &str, radix: i32) -> Option<i64> {
    let t = ref_trim_js_start(s);
    let mut bytes = t.as_bytes();
    let mut neg = false;
    if let Some(&b'-') = bytes.first() {
        neg = true;
        bytes = &bytes[1..];
    } else if let Some(&b'+') = bytes.first() {
        bytes = &bytes[1..];
    }
    let mut r = radix;
    let mut strip_prefix = true;
    if r != 0 {
        if !(2..=36).contains(&r) {
            return None;
        }
        if r != 16 {
            strip_prefix = false;
        }
    } else {
        r = 10;
    }
    if strip_prefix && bytes.len() >= 2 && bytes[0] == b'0' && (bytes[1] == b'x' || bytes[1] == b'X') {
        r = 16;
        bytes = &bytes[2..];
    }
    let mut acc: i128 = 0;
    let mut seen = false;
    for &b in bytes {
        let d = match b {
            b'0'..=b'9' => (b - b'0') as i32,
            b'a'..=b'z' => (b - b'a') as i32 + 10,
            b'A'..=b'Z' => (b - b'A') as i32 + 10,
            _ => break,
        };
        if d >= r {
            break;
        }
        seen = true;
        acc = acc.checked_mul(r as i128)?.checked_add(d as i128)?;
        let signed = if neg { -acc } else { acc };
        if i64::try_from(signed).is_err() {
            return None;
        }
    }
    if !seen {
        return None;
    }
    i64::try_from(if neg { -acc } else { acc }).ok()
}

/// ECMA-262 19.2.4 parseFloat(string) adapted to `Option<f64>`.
fn ref_parse_float_prefix(s: &str) -> Option<f64> {
    let t = ref_trim_js_start(s);
    if t.is_empty() {
        return None;
    }
    let bytes = t.as_bytes();
    let mut i = 0;
    let neg = if bytes[0] == b'-' {
        i = 1;
        true
    } else if bytes[0] == b'+' {
        i = 1;
        false
    } else {
        false
    };
    if t[i..].starts_with("Infinity") {
        return Some(if neg { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    let mut seen_digit = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        seen_digit = true;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            seen_digit = true;
            i += 1;
        }
    }
    if !seen_digit {
        return None;
    }
    let mut end = i;
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut e = i + 1;
        if e < bytes.len() && (bytes[e] == b'+' || bytes[e] == b'-') {
            e += 1;
        }
        let e_start = e;
        while e < bytes.len() && bytes[e].is_ascii_digit() {
            e += 1;
        }
        if e > e_start {
            end = e;
        }
    }
    t[..end].parse::<f64>().ok()
}

/// ECMA-262 21.3.2.28 Math.round(x) using exact bit decomposition (independent of floor()).
fn ref_js_round(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 || x.is_infinite() {
        return x;
    }
    let bits = x.to_bits();
    let neg = (bits >> 63) != 0;
    let exp = (((bits >> 52) & 0x7ff) as i32) - 1023;
    let mant = (bits & 0x000f_ffff_ffff_ffff) | (1u64 << 52);
    if exp >= 52 {
        return x;
    }
    if exp < -1 {
        // |x| < 0.5
        return if neg { -0.0 } else { 0.0 };
    }
    if exp == -1 {
        // 0.5 <= |x| < 1.0
        if !neg {
            return 1.0;
        }
        // -1.0 < x <= -0.5: -0.5 -> -0.0, strictly < -0.5 -> -1.0
        return if mant == (1u64 << 52) { -0.0 } else { -1.0 };
    }
    // 0 <= exp < 52: fractional bits are the lowest (52 - exp) bits of `mant`.
    let frac_bits = (52 - exp) as u32;
    let frac_mask = (1u64 << frac_bits) - 1;
    let int_part = (mant >> frac_bits) as f64;
    let frac = mant & frac_mask;
    let half = 1u64 << (frac_bits - 1);
    if !neg {
        if frac >= half {
            int_part + 1.0
        } else {
            int_part
        }
    } else if frac > half {
        -(int_part + 1.0)
    } else {
        -int_part
    }
}

/// ECMA-262 6.1.6.1.6 Number::remainder(n, d)
fn ref_js_mod(x: f64, y: f64) -> f64 {
    if x.is_nan() || y.is_nan() || x.is_infinite() || y == 0.0 {
        return f64::NAN;
    }
    if y.is_infinite() || x == 0.0 {
        return x;
    }
    x % y
}

fn canon_bits(x: f64) -> u64 {
    if x.is_nan() {
        0x7ff8_0000_0000_0000
    } else {
        x.to_bits()
    }
}

struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn range_usize(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next_u64() as usize) % (hi - lo + 1)
    }
    fn range_i32(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next_u64() % ((hi - lo + 1) as u64)) as i32
    }
}

// =============================================================================
// 1. ECMAScript specification case table (pinned end-to-end assertions)
// =============================================================================

#[test]
fn ecmascript_spec_pinned_table() {
    let src = r#"
import { Log } from "host:log";
import { bitsOf, fromBits } from "std/math";
import {
  isJsSpace, trimJs, trimJsStart, trimJsEnd,
  toJsString, jsNumber, parseIntPrefix, parseFloatPrefix,
  jsRound, jsMod
} from "std/js";

function fmtIntOpt(v: i64 | null): string {
  return v === null ? "null" : v.toString();
}

function fmtFloatOpt(v: f64 | null): string {
  if (v === null) {
    return "null";
  }
  return bitsOf(v).toString();
}

export function main(log: Log): void {
  // ECMA-262 12.2 & 12.3 & 22.1.3.31: all 25 JS whitespace chars vs U+180E/U+0085/U+200B
  const allSpaces = "\u{0009}\u{000a}\u{000b}\u{000c}\u{000d}\u{0020}\u{00a0}\u{1680}\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";
  log.write(2, `trim_all=${trimJs(allSpaces + "ok" + allSpaces)}|s=${trimJsStart(" \u{3000}x ")}|e=${trimJsEnd(" x\u{feff} ")}`);
  log.write(2, `non_ws=${isJsSpace(0x180eu32)},${isJsSpace(0x0085u32)},${isJsSpace(0x200bu32)},${trimJs("\u{180e}a\u{0085}").byteLength}`);

  // ECMA-262 6.1.6.1.20 Number::toString(x, 10)
  const negZero = fromBits(0x8000_0000_0000_0000u64);
  const justBelow1e6 = fromBits(bitsOf(1e-6) - 1u64);
  log.write(2, `str_spec=${toJsString(0.0 / 0.0)}|${toJsString(0.0)}|${toJsString(negZero)}|${toJsString(1.0 / 0.0)}|${toJsString(-1.0 / 0.0)}`);
  log.write(2, `str_thresh=${toJsString(1e-7)}|${toJsString(justBelow1e6)}|${toJsString(1e-6)}|${toJsString(1.23e-6)}|${toJsString(1e-5)}|${toJsString(1e-4)}`);
  log.write(2, `str_large=${toJsString(1e15)}|${toJsString(1e16)}|${toJsString(1e20)}|${toJsString(1e21)}|${toJsString(-1.5e21)}`);

  // ECMA-262 7.1.4.1 StringToNumber
  log.write(2, `num_ws=${bitsOf(jsNumber(""))}|${bitsOf(jsNumber("\u{2003}\u{feff}"))}|${bitsOf(jsNumber(" -0 "))}|${bitsOf(jsNumber(" -0e5 "))}`);
  log.write(2, `num_inf=${toJsString(jsNumber("Infinity"))}|${toJsString(jsNumber("+Infinity"))}|${toJsString(jsNumber(" -Infinity "))}|${toJsString(jsNumber("inf"))}|${toJsString(jsNumber("INFINITY"))}|${toJsString(jsNumber("NaN"))}`);
  log.write(2, `num_radix=${toJsString(jsNumber("0x10"))}|${toJsString(jsNumber("0XFF"))}|${toJsString(jsNumber("0o77"))}|${toJsString(jsNumber("0b101"))}|${toJsString(jsNumber("-0x10"))}|${toJsString(jsNumber("010"))}|${toJsString(jsNumber("0x"))}`);

  // ECMA-262 19.2.5 parseInt
  log.write(2, `pi=${fmtIntOpt(parseIntPrefix("42"))}|${fmtIntOpt(parseIntPrefix("0x10"))}|${fmtIntOpt(parseIntPrefix("0x10", 10))}|${fmtIntOpt(parseIntPrefix("0x10", 16))}|${fmtIntOpt(parseIntPrefix("0x", 16))}|${fmtIntOpt(parseIntPrefix("0x", 10))}|${fmtIntOpt(parseIntPrefix(" -123px"))}|${fmtIntOpt(parseIntPrefix("010"))}|${fmtIntOpt(parseIntPrefix("10", 1))}`);

  // ECMA-262 19.2.4 parseFloat
  log.write(2, `pf=${fmtFloatOpt(parseFloatPrefix(""))}|${fmtFloatOpt(parseFloatPrefix("NaN"))}|${fmtFloatOpt(parseFloatPrefix("0x10"))}|${fmtFloatOpt(parseFloatPrefix("12e+abc"))}|${fmtFloatOpt(parseFloatPrefix(".5e+"))}|${fmtFloatOpt(parseFloatPrefix("-0px"))}|${fmtFloatOpt(parseFloatPrefix("+InfinityX"))}`);

  // ECMA-262 21.3.2.28 Math.round
  const justBelowHalf = fromBits(0x3fdf_ffff_ffff_ffffu64); // 0.5 - 2^-54
  const justBelowNegHalf = fromBits(0xbfe0_0000_0000_0001u64); // -0.5 - 2^-53
  log.write(2, `rnd=${bitsOf(jsRound(0.5))}|${bitsOf(jsRound(2.5))}|${bitsOf(jsRound(-0.5))}|${bitsOf(jsRound(-1.5))}|${bitsOf(jsRound(justBelowHalf))}|${bitsOf(jsRound(justBelowNegHalf))}|${bitsOf(jsRound(negZero))}`);

  // ECMA-262 6.1.6.1.6 Number::remainder
  log.write(2, `mod=${bitsOf(jsMod(-4.0, 2.0))}|${bitsOf(jsMod(negZero, 5.0))}|${bitsOf(jsMod(negZero, 1.0 / 0.0))}|${jsMod(-5.0, 2.0)}|${jsMod(5.0, -2.0)}|${toJsString(jsMod(1.0, 0.0))}`);
}
"#;
    run_log(
        src,
        &[
            "trim_all=ok|s=x |e= x",
            "non_ws=false,false,false,6",
            "str_spec=NaN|0|0|Infinity|-Infinity",
            &format!(
                "str_thresh=1e-7|{}|0.000001|0.00000123|0.00001|0.0001",
                ref_to_js_string(f64::from_bits(1e-6f64.to_bits() - 1))
            ),
            "str_large=1000000000000000|10000000000000000|100000000000000000000|1e+21|-1.5e+21",
            &format!(
                "num_ws=0|0|{}|{}",
                (-0.0f64).to_bits(),
                (-0.0f64).to_bits()
            ),
            "num_inf=Infinity|Infinity|-Infinity|NaN|NaN|NaN",
            "num_radix=16|255|63|5|NaN|10|NaN",
            "pi=42|16|0|16|null|0|-123|10|null",
            &format!(
                "pf=null|null|0|{}|{}|{}|{}",
                12.0f64.to_bits(),
                0.5f64.to_bits(),
                (-0.0f64).to_bits(),
                f64::INFINITY.to_bits()
            ),
            &format!(
                "rnd={}|{}|{}|{}|0|{}|{}",
                1.0f64.to_bits(),
                3.0f64.to_bits(),
                (-0.0f64).to_bits(),
                (-1.0f64).to_bits(),
                (-1.0f64).to_bits(),
                (-0.0f64).to_bits()
            ),
            &format!(
                "mod={}|{}|{}|-1|1|NaN",
                (-0.0f64).to_bits(),
                (-0.0f64).to_bits(),
                (-0.0f64).to_bits()
            ),
        ],
    );
}

// =============================================================================
// 2. Differential tests against independent Rust references
// =============================================================================

fn driver_prog() -> Prog {
    let src = r#"
import { bitsOf, fromBits } from "std/math";
import { byteAt, repeat } from "std/string";
import {
  isJsSpace, trimJs, trimJsStart, trimJsEnd,
  toJsString, jsNumber, parseIntPrefix, parseFloatPrefix,
  jsRound, jsMod
} from "std/js";

let LAST_STR: string = "";
let WORK_STR: string = "";
let WORK_PREFIX: string = "";
let WORK_SUFFIX: string = "";

@host export function h_set_work_prefix(prefix: string): void {
  WORK_PREFIX = prefix;
}

@host export function h_set_work_suffix(suffix: string): void {
  WORK_SUFFIX = suffix;
}

@host export function h_set_work_repeat(unit: string, count: i32): void {
  WORK_STR = WORK_PREFIX + repeat(unit, count) + WORK_SUFFIX;
}

@host export function h_bench_trim(): i32 {
  const r = trimJs(WORK_STR);
  return r.byteLength;
}

@host export function h_bench_js_number(): u64 {
  return bitsOf(jsNumber(WORK_STR));
}

@host export function h_bench_parse_float(): i32 {
  return parseFloatPrefix(WORK_STR) === null ? 0 : 1;
}

@host export function h_bench_parse_int(radix: i32): i32 {
  return parseIntPrefix(WORK_STR, radix) === null ? 0 : 1;
}

@host export function h_str_word(word_idx: i32): u64 {
  const n = LAST_STR.byteLength;
  const start = word_idx * 8;
  let w: u64 = 0u64;
  let k: i32 = 0;
  while (k < 8 && start + k < n) {
    w = w | ((byteAt(LAST_STR, start + k) as u64) << ((k * 8) as u64));
    k++;
  }
  return w;
}

@host export function h_clear_str(): void {
  LAST_STR = "";
  WORK_STR = "";
  WORK_PREFIX = "";
  WORK_SUFFIX = "";
}

@host export function h_is_space(cp: u32): i32 {
  return isJsSpace(cp) ? 1 : 0;
}

@host export function h_trim(s: string): i32 {
  LAST_STR = trimJs(s);
  return LAST_STR.byteLength;
}

@host export function h_trim_start(s: string): i32 {
  LAST_STR = trimJsStart(s);
  return LAST_STR.byteLength;
}

@host export function h_trim_end(s: string): i32 {
  LAST_STR = trimJsEnd(s);
  return LAST_STR.byteLength;
}

@host export function h_to_js_string(bits: u64): i32 {
  LAST_STR = toJsString(fromBits(bits));
  return LAST_STR.byteLength;
}

@host export function h_js_number(s: string): u64 {
  return bitsOf(jsNumber(s));
}

@host export function h_parse_int_ok(s: string, radix: i32): i32 {
  return parseIntPrefix(s, radix) === null ? 0 : 1;
}

@host export function h_parse_int_val(s: string, radix: i32): i64 {
  return parseIntPrefix(s, radix) ?? 0;
}

@host export function h_parse_float_ok(s: string): i32 {
  return parseFloatPrefix(s) === null ? 0 : 1;
}

@host export function h_parse_float_bits(s: string): u64 {
  const v = parseFloatPrefix(s);
  return v === null ? 0u64 : bitsOf(v);
}

@host export function h_js_round(bits: u64): u64 {
  return bitsOf(jsRound(fromBits(bits)));
}

@host export function h_js_mod(a_bits: u64, b_bits: u64): u64 {
  return bitsOf(jsMod(fromBits(a_bits), fromBits(b_bits)));
}
"#;
    let wasm = common::compile(src);
    Prog::from_wasm_limits(
        wasm,
        Limits {
            fuel_per_call: 50_000_000,
            ..Limits::default()
        },
    )
}

fn call_str(p: &mut Prog, f: &str, args: &[Value]) -> String {
    let len = call_i32(p, f, args) as usize;
    let mut bytes = Vec::with_capacity(len);
    let words = len.div_ceil(8);
    for w_idx in 0..words {
        let w = call_u64(p, "h_str_word", &[Value::I32(w_idx as i32)]);
        for b in 0..8 {
            if bytes.len() < len {
                bytes.push(((w >> (b * 8)) & 0xff) as u8);
            }
        }
    }
    p.call("h_clear_str", &[]);
    String::from_utf8(bytes).expect("valid UTF-8")
}

fn call_i32(p: &mut Prog, f: &str, args: &[Value]) -> i32 {
    match p.call(f, args).into_iter().next().unwrap() {
        Value::I32(v) => v,
        other => panic!("expected I32, got {other:?}"),
    }
}

fn call_i64(p: &mut Prog, f: &str, args: &[Value]) -> i64 {
    match p.call(f, args).into_iter().next().unwrap() {
        Value::I64(v) => v,
        other => panic!("expected I64, got {other:?}"),
    }
}

fn call_u64(p: &mut Prog, f: &str, args: &[Value]) -> u64 {
    match p.call(f, args).into_iter().next().unwrap() {
        Value::I64(v) => v as u64,
        other => panic!("expected I64(u64), got {other:?}"),
    }
}

#[test]
fn diff_trim_js_and_whitespace_table() {
    let mut p = driver_prog();
    // Exhaustively check BMP whitespace/control/punctuation neighborhood + boundary code points.
    let mut cps: Vec<u32> = (0u32..=0x3f).collect();
    cps.extend(0x7eu32..=0xa5);
    cps.extend([0x167fu32, 0x1680, 0x1681, 0x180d, 0x180e, 0x180f]);
    cps.extend(0x1ffeu32..=0x2035);
    cps.extend([0x205eu32, 0x205f, 0x2060, 0x2fff, 0x3000, 0x3001, 0xfefeu32, 0xfeff, 0xff00, 0x1f600]);
    for cp in cps {
        let got = call_i32(&mut p, "h_is_space", &[Value::I32(cp as i32)]);
        let want = i32::from(ref_is_js_space_cp(cp));
        assert_eq!(got, want, "isJsSpace(U+{cp:04X})");
    }

    let ws_pool = [
        "\u{0009}", "\u{000A}", "\u{000B}", "\u{000C}", "\u{000D}", " ", "\u{00A0}",
        "\u{1680}", "\u{2000}", "\u{2003}", "\u{200A}", "\u{2028}", "\u{2029}",
        "\u{202F}", "\u{205F}", "\u{3000}", "\u{FEFF}",
    ];
    let non_ws_pool = [
        "a", "Z", "0", "\u{180E}", "\u{0085}", "\u{200B}", "\u{2060}", "ś", "€", "🦀",
    ];
    let mut rng = Rng(fuzz_seed::seed("diff_trim_js", 0x511a_1001));
    let mut samples: Vec<String> = vec![
        String::new(),
        "a".into(),
        " \u{3000}\u{FEFF}".into(),
        "\u{180E}\u{2003}x\u{2028}\u{200B}".into(),
        "😀\u{3000}🦀".into(),
    ];
    for _ in 0..400 {
        let mut s = String::new();
        for _ in 0..rng.range_usize(0, 5) {
            s.push_str(ws_pool[rng.range_usize(0, ws_pool.len() - 1)]);
        }
        let body_len = rng.range_usize(0, 6);
        for _ in 0..body_len {
            if rng.next_u64().is_multiple_of(3) {
                s.push_str(ws_pool[rng.range_usize(0, ws_pool.len() - 1)]);
            } else {
                s.push_str(non_ws_pool[rng.range_usize(0, non_ws_pool.len() - 1)]);
            }
        }
        for _ in 0..rng.range_usize(0, 5) {
            s.push_str(ws_pool[rng.range_usize(0, ws_pool.len() - 1)]);
        }
        samples.push(s);
    }
    for s in samples {
        let arg = [Value::Str(s.clone())];
        assert_eq!(call_str(&mut p, "h_trim", &arg), ref_trim_js(&s), "trimJs({s:?})");
        assert_eq!(call_str(&mut p, "h_trim_start", &arg), ref_trim_js_start(&s), "trimJsStart({s:?})");
        assert_eq!(call_str(&mut p, "h_trim_end", &arg), ref_trim_js_end(&s), "trimJsEnd({s:?})");
    }
    p.finish();
}

#[test]
fn diff_to_js_string_against_dragon4() {
    let mut p = driver_prog();
    let mut vals: Vec<f64> = vec![
        0.0,
        -0.0,
        1.0,
        -1.0,
        0.1,
        0.2 + 0.1,
        1e-4,
        9.999999999999999e-5,
        1e-5,
        1e-6,
        1.2345678901234567e-6,
        f64::from_bits(1e-6f64.to_bits() - 1),
        1e-7,
        5e-324,
        -5e-324,
        f64::MIN_POSITIVE,
        1e15,
        9_999_999_999_999_998.0,
        1e16,
        1.2345678901234568e17,
        1e20,
        9.999999999999999e20,
        1e21,
        -1e21,
        1.23e21,
        1e23,
        f64::MAX,
        f64::MIN,
        f64::NAN,
        f64::from_bits(0xfff8_0000_0000_1234),
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    // Add values directly around the 1e-6, 1e-4, 1e16, 1e21 thresholds.
    for anchor in [1e-7f64, 1e-6, 1e-5, 1e-4, 1e15, 1e16, 1e20, 1e21] {
        let b = anchor.to_bits();
        for delta in -3i64..=3 {
            vals.push(f64::from_bits(b.wrapping_add_signed(delta)));
            vals.push(-f64::from_bits(b.wrapping_add_signed(delta)));
        }
    }
    let mut rng = Rng(fuzz_seed::seed("diff_to_js_string", 0x511a_2002));
    for _ in 0..600 {
        vals.push(f64::from_bits(rng.next_u64()));
    }
    // Also random values specifically in [1e-8, 1e-3] and [1e14, 1e23]
    for _ in 0..200 {
        let exp = rng.range_i32(-8, -3);
        let mant = (rng.next_u64() % 900_000_000_000_000) as f64 / 100_000_000_000_000.0 + 1.0;
        vals.push(mant * 10f64.powi(exp));
        let exp_hi = rng.range_i32(14, 23);
        vals.push(mant * 10f64.powi(exp_hi));
    }

    for (idx, x) in vals.into_iter().enumerate() {
        if idx > 0 && idx % 1000 == 0 {
            p.finish();
            p = driver_prog();
        }
        let got = call_str(&mut p, "h_to_js_string", &[Value::I64(x.to_bits() as i64)]);
        let want = ref_to_js_string(x);
        assert_eq!(got, want, "toJsString({x:e} [{:#018x}])", x.to_bits());
    }
    p.finish();
}

#[test]
fn diff_js_number_and_parse_prefixes() {
    let mut p = driver_prog();
    let mut inputs: Vec<String> = [
        "", "   ", "\u{2003}\u{FEFF}\u{000B}\u{00A0}", "\u{180E}1", "\u{200B}1",
        "0", "-0", "+0", " -0.0 ", "-0e10", "-1e-400", "1e-400", "1e400", "-1e400",
        "Infinity", "+Infinity", "-Infinity", "  -Infinity\u{3000}",
        "InfinityAndBeyond", "-Infinity123", "inf", "-inf", "INFINITY", "infinity", "NaN", "nan",
        "0x0", "0x10", "0XFF", "0o0", "0o77", "0O123", "0b0", "0b101101", "0B111",
        "-0x10", "+0x10", "-0o10", "+0b10", "0x", "0X", "0o", "0b", "0x1.5", "0o8", "0b2",
        "0x1_0", "1_000", "010", "-010", "+010",
        // Large hex/octal/binary precision & overflow boundaries
        "0x1fffffffffffff",      // 2^53 - 1 (exact)
        "0x20000000000000",      // 2^53 (exact)
        "0x20000000000001",      // 2^53 + 1 (ties to even -> 2^53)
        "0x20000000000002",      // 2^53 + 2 (exact)
        "0x20000000000003",      // 2^53 + 3 (ties to even -> 2^53 + 4)
        "0x1fffffffffffff800",   // round with sticky
        // Decimal & prefix boundaries
        "1.", ".5", "+.5", "-.5", "12.e3", ".", "+.", "-.", ".e5", "1e", "1e+", "1e-",
        "12e", "12e+abc", "12e-5x", "12.34.56", "123px", "+ 123", "- 123",
        "9223372036854775807", "-9223372036854775808", "9223372036854775808", "-9223372036854775809",
        "0x1z", "-0x", "+0x", "0xZZ", "1e5", "zz",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    inputs.extend([
        format!("0x1{}0", "0".repeat(255)), // 2^1024 -> Infinity
        format!("0x{}f", "f".repeat(255)),  // 2^1024 - 1 -> Infinity
        format!("0x{}000", "f".repeat(13)),
        format!("0b1{}", "0".repeat(1024)),
        format!("0b{}", "1".repeat(54)),
        format!("0o{}", "7".repeat(342)),
    ]);
    let mut rng = Rng(fuzz_seed::seed("diff_js_number_prefix", 0x511a_3003));
    let chars = b"0123456789abcdefABCDEFxzXZobOB.+ -eE\t\n_";
    for _ in 0..700 {
        let mut s = String::new();
        if rng.next_u64().is_multiple_of(4) {
            s.push('\u{3000}');
        }
        let len = rng.range_usize(1, 24);
        for _ in 0..len {
            let idx = rng.range_usize(0, chars.len() - 1);
            s.push(chars[idx] as char);
        }
        if rng.next_u64().is_multiple_of(5) {
            s.push('\u{2028}');
        }
        inputs.push(s);
    }

    let radices = [0, 2, 8, 10, 16, 36, 1, -1, 37];
    for (idx, s) in inputs.iter().enumerate() {
        if idx > 0 && idx % 500 == 0 {
            p.finish();
            p = driver_prog();
        }
        let arg = [Value::Str(s.clone())];
        let got_num = call_u64(&mut p, "h_js_number", &arg);
        let want_num = canon_bits(ref_js_number(s));
        assert_eq!(got_num, want_num, "jsNumber({s:?})");

        let got_pf_ok = call_i32(&mut p, "h_parse_float_ok", &arg);
        match ref_parse_float_prefix(s) {
            None => assert_eq!(got_pf_ok, 0, "parseFloatPrefix({s:?}) expected null"),
            Some(w) => {
                assert_eq!(got_pf_ok, 1, "parseFloatPrefix({s:?}) expected Some");
                let got_pf_bits = call_u64(&mut p, "h_parse_float_bits", &arg);
                assert_eq!(got_pf_bits, canon_bits(w), "parseFloatPrefix({s:?}) bits");
            }
        }

        for &rad in &radices {
            if idx % 3 != 0 && rad != 0 && rad != 10 && rad != 16 {
                continue;
            }
            let r_args = [Value::Str(s.clone()), Value::I32(rad)];
            let got_ok = call_i32(&mut p, "h_parse_int_ok", &r_args);
            match ref_parse_int_prefix(s, rad) {
                None => assert_eq!(got_ok, 0, "parseIntPrefix({s:?}, {rad}) expected null"),
                Some(w) => {
                    assert_eq!(got_ok, 1, "parseIntPrefix({s:?}, {rad}) expected Some({w})");
                    let got_val = call_i64(&mut p, "h_parse_int_val", &r_args);
                    assert_eq!(got_val, w, "parseIntPrefix({s:?}, {rad})");
                }
            }
        }
    }
    p.finish();
}

#[test]
fn diff_js_round_and_js_mod() {
    let mut p = driver_prog();
    let mut xs = vec![
        0.0,
        -0.0,
        0.5,
        -0.5,
        1.5,
        -1.5,
        2.5,
        -2.5,
        0.49999999999999994,
        -0.5000000000000001,
        -1e-20,
        5e-324,
        -5e-324,
        4503599627370495.5,
        4503599627370496.0,
        4503599627370497.0,
        -4503599627370497.0,
        f64::MAX,
        f64::MIN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ];
    let mut rng = Rng(fuzz_seed::seed("diff_js_round_mod", 0x511a_4004));
    for _ in 0..800 {
        let bits = rng.next_u64();
        xs.push(f64::from_bits(bits));
        // Also values in [-10, 10] with fractional parts
        let v = ((rng.next_u64() % 20_000) as f64 - 10_000.0) / 1000.0;
        xs.push(v);
        // Exact .5 values
        let k = (rng.next_u64() % 2000) as f64 - 1000.0;
        xs.push(k + 0.5);
    }

    for &x in &xs {
        let got = call_u64(&mut p, "h_js_round", &[Value::I64(x.to_bits() as i64)]);
        let want = canon_bits(ref_js_round(x));
        assert_eq!(got, want, "jsRound({x:e} [{:#018x}])", x.to_bits());
    }

    let mod_pairs: Vec<(f64, f64)> = vec![
        (-0.0, 5.0),
        (-0.0, -5.0),
        (0.0, -5.0),
        (-4.0, 2.0),
        (-4.0, -2.0),
        (4.0, -2.0),
        (-5.0, 2.0),
        (5.0, -2.0),
        (-12.0, 6.0),
        (-0.0, f64::INFINITY),
        (-0.0, f64::NEG_INFINITY),
        (3.5, f64::INFINITY),
        (1.0, 0.0),
        (1.0, -0.0),
        (f64::INFINITY, 2.0),
        (f64::NEG_INFINITY, 2.0),
        (f64::NAN, 2.0),
        (2.0, f64::NAN),
    ];
    for (a, b) in mod_pairs {
        let got = call_u64(
            &mut p,
            "h_js_mod",
            &[Value::I64(a.to_bits() as i64), Value::I64(b.to_bits() as i64)],
        );
        let want = canon_bits(ref_js_mod(a, b));
        assert_eq!(got, want, "jsMod({a}, {b})");
    }
    for _ in 0..400 {
        let a = f64::from_bits(rng.next_u64());
        let b = f64::from_bits(rng.next_u64());
        let got = call_u64(
            &mut p,
            "h_js_mod",
            &[Value::I64(a.to_bits() as i64), Value::I64(b.to_bits() as i64)],
        );
        let want = canon_bits(ref_js_mod(a, b));
        assert_eq!(got, want, "jsMod({a:e}, {b:e})");
    }
    p.finish();
}

// =============================================================================
// 3. Hostile inputs & fuel linearity tests
// =============================================================================

fn set_work_wrapped(p: &mut Prog, prefix: &str, unit: &str, count: i32, suffix: &str) {
    p.call("h_set_work_prefix", &[Value::Str(prefix.to_string())]);
    p.call("h_set_work_suffix", &[Value::Str(suffix.to_string())]);
    p.call("h_set_work_repeat", &[Value::Str(unit.to_string()), Value::I32(count)]);
}

#[test]
fn hostile_inputs_and_fuel_linearity() {
    let mut p = driver_prog();

    // 1. Multi-byte ECMAScript whitespace (3 bytes per char): 100 vs 4000 chars (40x length).
    // Build repeated strings inside guest via `WORK_STR` to avoid `HOST_PAYLOAD_MAX` (16 KiB).
    let mut bench_ws = |bench_fn: &str, count: i32| -> u64 {
        set_work_wrapped(&mut p, "", "\u{3000}", count, "42");
        p.call(bench_fn, &[]);
        p.rt.last_fuel_used()
    };
    let t1 = bench_ws("h_bench_trim", 100);
    let t4k = bench_ws("h_bench_trim", 4000);
    assert!(t4k < t1 * 60, "trimJs not linear: 100={t1}, 4000={t4k}");

    let n1 = bench_ws("h_bench_js_number", 100);
    let n4k = bench_ws("h_bench_js_number", 4000);
    assert!(n4k < n1 * 60, "jsNumber ws not linear: 100={n1}, 4000={n4k}");

    let pf1 = bench_ws("h_bench_parse_float", 100);
    let pf4k = bench_ws("h_bench_parse_float", 4000);
    assert!(pf4k < pf1 * 60, "parseFloatPrefix ws not linear: 100={pf1}, 4000={pf4k}");

    let mut bench_pi = |count: i32, radix: i32| -> u64 {
        set_work_wrapped(&mut p, "", "\u{2003}", count, "42");
        p.call("h_bench_parse_int", &[Value::I32(radix)]);
        p.rt.last_fuel_used()
    };
    let i1 = bench_pi(100, 10);
    let i4k = bench_pi(4000, 10);
    assert!(i4k < i1 * 60, "parseIntPrefix ws not linear: 100={i1}, 4000={i4k}");

    // 2. Long hex/decimal leading zeros (100 vs 4000 chars).
    set_work_wrapped(&mut p, "0x", "0", 100, "1");
    p.call("h_bench_js_number", &[]);
    let h1 = p.rt.last_fuel_used();
    set_work_wrapped(&mut p, "0x", "0", 4000, "1");
    p.call("h_bench_js_number", &[]);
    let h4k = p.rt.last_fuel_used();
    assert!(h4k < h1 * 60, "jsNumber hex zeros not linear: 100={h1}, 4000={h4k}");

    set_work_wrapped(&mut p, "0.", "0", 100, "1");
    p.call("h_bench_parse_float", &[]);
    let d1 = p.rt.last_fuel_used();
    set_work_wrapped(&mut p, "0.", "0", 4000, "1");
    p.call("h_bench_parse_float", &[]);
    let d4k = p.rt.last_fuel_used();
    assert!(d4k < d1 * 60, "parseFloatPrefix frac zeros not linear: 100={d1}, 4000={d4k}");

    // 3. Pathological adversarial strings must never trap or leak
    let hostile: [(&str, &str, i32, &str); 8] = [
        ("", "\u{3000}", 4000, ""),
        ("", "+", 4000, ""),
        ("", "0x", 2000, ""),
        ("", "1.", 2000, ""),
        ("", "1e", 2000, ""),
        ("-0x", "f", 4000, ""),
        ("9", "9", 4000, ""),
        ("0x", "f", 4000, ""),
    ];
    for &(pre, unit, cnt, suf) in &hostile {
        set_work_wrapped(&mut p, pre, unit, cnt, suf);
        let _ = call_i32(&mut p, "h_bench_trim", &[]);
        let _ = call_u64(&mut p, "h_bench_js_number", &[]);
        let _ = call_i32(&mut p, "h_bench_parse_float", &[]);
        let _ = call_i32(&mut p, "h_bench_parse_int", &[Value::I32(0)]);
    }

    // 4. Scalar functions cost minimal bounded fuel
    p.call("h_to_js_string", &[Value::I64(1e21f64.to_bits() as i64)]);
    let f_str = p.rt.last_fuel_used();
    p.call("h_js_round", &[Value::I64((-0.5f64).to_bits() as i64)]);
    let f_rnd = p.rt.last_fuel_used();
    p.call("h_js_mod", &[Value::I64(f64::MAX.to_bits() as i64), Value::I64(f64::from_bits(1).to_bits() as i64)]);
    let f_mod = p.rt.last_fuel_used();
    assert!(f_str < 50_000 && f_rnd < 10_000 && f_mod < 100_000);

    eprintln!(
        "[std/js fuel] trim 100={t1} 4k={t4k}; jsNum_ws 100={n1} 4k={n4k}; hex0 100={h1} 4k={h4k}; pf_ws 100={pf1} 4k={pf4k}; pf_z 100={d1} 4k={d4k}; pi_ws 100={i1} 4k={i4k}; toJsString={f_str} jsRound={f_rnd} jsMod_worst={f_mod}"
    );
    p.call("h_clear_str", &[]);
    p.finish();
}
