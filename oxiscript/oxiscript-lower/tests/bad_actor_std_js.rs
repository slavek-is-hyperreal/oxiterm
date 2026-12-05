//! BAD ACTOR adversarial audit tests for `std/js`.
//!
//! All oracles in this file are independent of `oxiscript/std/js.oxs` and of the
//! references in `tests/std_js.rs`:
//! - `isJsSpace` / `trimJs*`: exhaustive scan over `0..=0x110000` + `u32::MAX`,
//!   plus char-iterator trimming against ECMA-262 §12.2/§12.3 tables.
//! - `toJsString`: direct ECMA-262 §6.1.6.1.20 property oracle (syntax, Rust
//!   `str::parse::<f64>` round-trip, strict shortest-length proof, exact BigInt
//!   closest + even-significand tie verification) plus spec tables.
//! - `jsNumber`: bit-vector radix parser (base 2/8/16) and strict ECMA-262
//!   §7.1.4.1.1 validator + Rust `str::parse::<f64>`.
//! - `parseIntPrefix`: prefix scanner + `i64::from_str_radix`.
//! - `parseFloatPrefix`: prefix scanner + `str::parse::<f64>`.
//! - `jsRound`: exact `i128` Euclidean rounding of `x + 0.5`.
//! - `jsMod`: exact `u128` modular exponentiation `mx * 2^(ex - ey) mod my`
//!   cross-checked against Rust `%`.

#![allow(clippy::pedantic)]

mod common;
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

use common::Prog;
use oxiscript_runtime::{Limits, Value};

// =============================================================================
// Independent ECMA-262 oracles
// =============================================================================

/// Exact 25 code points of ECMA-262 §12.2 WhiteSpace + §12.3 LineTerminator.
const JS_SPACES: [u32; 25] = [
    0x0009, 0x000A, 0x000B, 0x000C, 0x000D, 0x0020, 0x00A0, 0x1680, 0x2000, 0x2001, 0x2002,
    0x2003, 0x2004, 0x2005, 0x2006, 0x2007, 0x2008, 0x2009, 0x200A, 0x2028, 0x2029, 0x202F,
    0x205F, 0x3000, 0xFEFF,
];

fn oracle_is_js_space(cp: u32) -> bool {
    JS_SPACES.binary_search(&cp).is_ok()
}

fn oracle_trim_start(s: &str) -> &str {
    let mut start = s.len();
    for (idx, ch) in s.char_indices() {
        if !oracle_is_js_space(ch as u32) {
            start = idx;
            break;
        }
    }
    &s[start..]
}

fn oracle_trim_end(s: &str) -> &str {
    let mut end = 0;
    for (idx, ch) in s.char_indices() {
        if !oracle_is_js_space(ch as u32) {
            end = idx + ch.len_utf8();
        }
    }
    &s[..end]
}

fn oracle_trim(s: &str) -> &str {
    oracle_trim_end(oracle_trim_start(s))
}

// -----------------------------------------------------------------------------
// Exact unsigned big integer (base 10^9 limbs) ONLY for verifying ECMA-262
// Number::toString closest/tie distance properties (not Dragon4).
// -----------------------------------------------------------------------------

#[derive(Clone, Eq, PartialEq)]
struct DecBig(Vec<u32>);

impl DecBig {
    const BASE: u64 = 1_000_000_000;

    fn from_u64(mut v: u64) -> Self {
        let mut limbs = Vec::new();
        while v > 0 {
            limbs.push((v % Self::BASE) as u32);
            v /= Self::BASE;
        }
        Self(limbs)
    }

    fn cmp_dec(&self, other: &Self) -> std::cmp::Ordering {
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

    fn mul_small(&mut self, m: u32) {
        if self.0.is_empty() || m == 0 {
            self.0.clear();
            return;
        }
        let mut carry = 0u64;
        for limb in &mut self.0 {
            let p = u64::from(*limb) * u64::from(m) + carry;
            *limb = (p % Self::BASE) as u32;
            carry = p / Self::BASE;
        }
        while carry > 0 {
            self.0.push((carry % Self::BASE) as u32);
            carry /= Self::BASE;
        }
    }

    fn mul_pow2(&mut self, mut p: u32) {
        while p >= 29 {
            self.mul_small(1 << 29);
            p -= 29;
        }
        if p > 0 {
            self.mul_small(1 << p);
        }
    }

    fn mul_pow5(&mut self, mut p: u32) {
        while p >= 12 {
            self.mul_small(5u32.pow(12));
            p -= 12;
        }
        if p > 0 {
            self.mul_small(5u32.pow(p));
        }
    }

    fn abs_diff(&self, other: &Self) -> Self {
        let (hi, lo) = match self.cmp_dec(other) {
            std::cmp::Ordering::Less => (other, self),
            _ => (self, other),
        };
        let mut out = Vec::with_capacity(hi.0.len());
        let mut borrow = 0i64;
        for (i, limb) in hi.0.iter().enumerate() {
            let a = i64::from(*limb);
            let b = i64::from(lo.0.get(i).copied().unwrap_or(0));
            let mut d = a - b - borrow;
            if d < 0 {
                d += Self::BASE as i64;
                borrow = 1;
            } else {
                borrow = 0;
            }
            out.push(d as u32);
        }
        while out.last() == Some(&0) {
            out.pop();
        }
        Self(out)
    }
}

/// Exact distance `|x - dec_val * 10^p|` scaled by a common positive factor
/// `2^max(0, -exp2, -p) * 5^max(0, -p)` so two candidates with the same `p`
/// can be compared with zero rounding error.
fn scaled_dist_to_f64(x_abs: f64, dec_val: u64, p: i32) -> DecBig {
    let bits = x_abs.to_bits();
    let raw_exp = ((bits >> 52) & 0x7ff) as i32;
    let raw_mant = bits & 0x000f_ffff_ffff_ffff;
    let (mant, exp2) = if raw_exp == 0 {
        (raw_mant, -1074)
    } else {
        (raw_mant | (1u64 << 52), raw_exp - 1075)
    };
    let shift2 = (-exp2).max(-p).max(0);
    let shift5 = (-p).max(0);

    let mut lhs = DecBig::from_u64(mant);
    lhs.mul_pow2((exp2 + shift2) as u32);
    lhs.mul_pow5(shift5 as u32);

    let mut rhs = DecBig::from_u64(dec_val);
    rhs.mul_pow2((p + shift2) as u32);
    rhs.mul_pow5((p + shift5) as u32);

    lhs.abs_diff(&rhs)
}

/// Verifies that `got` satisfies EVERY requirement of ECMA-262 §6.1.6.1.20
/// `Number::toString(x, 10)` directly from the specification definition:
/// 1. Special values (`NaN`, `0` for `±0`, `Infinity`, `-Infinity`).
/// 2. Exact syntactic format (positional for `-6 < n <= 21`, scientific otherwise,
///    `e+`/`e-`, no redundant leading/trailing zeros).
/// 3. Exact round-trip (`got.parse::<f64>() == x`).
/// 4. Strict minimality of digit count `k` (no `(k-1)`-digit decimal rounds to `x`).
/// 5. Closest candidate among `k`-digit decimals, breaking exact ties to even `s`.
fn assert_ecma262_number_to_string(x: f64, got: &str) {
    if x.is_nan() {
        assert_eq!(got, "NaN", "toJsString(NaN [{:#018x}])", x.to_bits());
        return;
    }
    if x == 0.0 {
        assert_eq!(got, "0", "toJsString(zero [{:#018x}])", x.to_bits());
        return;
    }
    if x.is_infinite() {
        let want = if x.is_sign_negative() {
            "-Infinity"
        } else {
            "Infinity"
        };
        assert_eq!(got, want, "toJsString(inf)");
        return;
    }

    // 1. Sign
    let (neg, body) = match got.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, got),
    };
    assert_eq!(
        neg,
        x.is_sign_negative(),
        "sign mismatch for {x:e} ({:#018x}): got {got:?}",
        x.to_bits()
    );
    assert!(!body.is_empty(), "empty body for {x:e}: got {got:?}");

    // 2. Parse (digits, n) and check exact ECMA-262 formatting rules.
    let (digits, n): (String, i32) = if let Some((mant_part, exp_part)) = body.split_once('e') {
        assert!(
            exp_part.starts_with('+') || exp_part.starts_with('-'),
            "scientific exponent missing sign for {x:e}: got {got:?}"
        );
        let exp_digits = &exp_part[1..];
        assert!(
            !exp_digits.is_empty()
                && exp_digits.bytes().all(|b| b.is_ascii_digit())
                && !(exp_digits.len() > 1 && exp_digits.starts_with('0')),
            "malformed exponent for {x:e}: got {got:?}"
        );
        let exp: i32 = exp_part.parse().expect("valid i32 exp");
        let n = exp + 1;
        assert!(
            !(-5..=21).contains(&n),
            "scientific notation used inside positional range [-5, 21] (n={n}) for {x:e}: got {got:?}"
        );
        let digits = if let Some((int_p, frac_p)) = mant_part.split_once('.') {
            assert_eq!(int_p.len(), 1, "bad sci int part for {x:e}: got {got:?}");
            assert!(!frac_p.is_empty(), "empty sci frac part for {x:e}: got {got:?}");
            assert!(
                !frac_p.ends_with('0'),
                "trailing zero in sci frac for {x:e}: got {got:?}"
            );
            format!("{int_p}{frac_p}")
        } else {
            assert_eq!(mant_part.len(), 1, "bad sci mantissa for {x:e}: got {got:?}");
            mant_part.to_string()
        };
        assert!(
            digits.bytes().all(|b| b.is_ascii_digit()) && !digits.starts_with('0'),
            "bad sci digits for {x:e}: got {got:?}"
        );
        (digits, n)
    } else if let Some(frac) = body.strip_prefix("0.") {
        assert!(!frac.is_empty(), "bare 0. for {x:e}: got {got:?}");
        assert!(
            frac.bytes().all(|b| b.is_ascii_digit()) && !frac.ends_with('0'),
            "bad 0.xxx fraction for {x:e}: got {got:?}"
        );
        let lead_zeros = frac.bytes().take_while(|&b| b == b'0').count();
        let digits = frac[lead_zeros..].to_string();
        assert!(!digits.is_empty(), "all-zero frac for {x:e}: got {got:?}");
        let n = -(lead_zeros as i32);
        assert!(
            (-5..=0).contains(&n),
            "0.xxx outside -6 < n <= 0 (n={n}) for {x:e}: got {got:?}"
        );
        (digits, n)
    } else if let Some((int_p, frac_p)) = body.split_once('.') {
        assert!(
            !int_p.is_empty()
                && !frac_p.is_empty()
                && int_p.bytes().all(|b| b.is_ascii_digit())
                && frac_p.bytes().all(|b| b.is_ascii_digit())
                && !int_p.starts_with('0')
                && !frac_p.ends_with('0'),
            "bad decimal positional form for {x:e}: got {got:?}"
        );
        let n = int_p.len() as i32;
        assert!(
            (1..=21).contains(&n),
            "positional decimal outside 0 < n <= 21 (n={n}) for {x:e}: got {got:?}"
        );
        (format!("{int_p}{frac_p}"), n)
    } else {
        assert!(
            body.bytes().all(|b| b.is_ascii_digit()) && !body.starts_with('0'),
            "bad integer positional form for {x:e}: got {got:?}"
        );
        let n = body.len() as i32;
        assert!(
            (1..=21).contains(&n),
            "integer positional outside 1 <= n <= 21 (n={n}) for {x:e}: got {got:?}"
        );
        let digits = body.trim_end_matches('0').to_string();
        (digits, n)
    };

    // 3. Round-trip via Rust std str::parse::<f64>.
    let reparsed: f64 = got
        .parse()
        .unwrap_or_else(|e| panic!("toJsString({x:e})={got:?} failed to parse: {e}"));
    assert_eq!(
        reparsed.to_bits(),
        x.to_bits(),
        "ROUND-TRIP BROKEN for {x:e} ({:#018x}): toJsString={got:?}, reparsed={reparsed:e} ({:#018x})",
        x.to_bits(),
        reparsed.to_bits()
    );

    let k = digits.len() as i32;
    let s_val: u64 = digits.parse().expect("digits fit in u64");
    let p = n - k;
    let x_abs = x.abs();

    // 4. Shortest check: if k > 1, neither floor nor ceil at k-1 digits may parse to x_abs.
    if k > 1 {
        let s_down = s_val / 10;
        let s_up = s_down + 1;
        let p_short = p + 1;
        for cand in [s_down, s_up] {
            let cand_str = format!("{cand}e{p_short}");
            let cand_f: f64 = cand_str.parse().unwrap();
            assert_ne!(
                cand_f.to_bits(),
                x_abs.to_bits(),
                "NOT SHORTEST for {x:e} ({:#018x}): got {got:?} (k={k}), but {cand_str} also parses to x",
                x.to_bits()
            );
        }
    }

    // 5. Closest & even-tie check against s_val - 1 and s_val + 1 (at same scale 10^p).
    let d_got = scaled_dist_to_f64(x_abs, s_val, p);
    for (label, neighbor) in [("s-1", s_val.checked_sub(1)), ("s+1", Some(s_val + 1))] {
        let Some(nb) = neighbor else { continue };
        if nb == 0 {
            continue;
        }
        let nb_str = format!("{nb}e{p}");
        let nb_f: f64 = nb_str.parse().unwrap();
        if nb_f.to_bits() != x_abs.to_bits() {
            continue;
        }
        let d_nb = scaled_dist_to_f64(x_abs, nb, p);
        match d_got.cmp_dec(&d_nb) {
            std::cmp::Ordering::Less => {}
            std::cmp::Ordering::Greater => {
                panic!(
                    "NOT CLOSEST for {x:e} ({:#018x}): got {got:?} (s={s_val}, p={p}), {label}={nb} is closer",
                    x.to_bits()
                );
            }
            std::cmp::Ordering::Equal => {
                assert_eq!(
                    s_val % 2,
                    0,
                    "TIE NOT BROKEN TO EVEN for {x:e} ({:#018x}): got {got:?} (odd s={s_val}, p={p}), tied with {label}={nb}",
                    x.to_bits()
                );
            }
        }
    }
}

/// Independent bit-vector radix-to-f64 converter (base 2/8/16).
fn oracle_radix_bits_to_f64(digits: &str, bpd: usize) -> f64 {
    if digits.is_empty() {
        return f64::NAN;
    }
    let radix = 1u32 << bpd;
    let mut bits: Vec<u8> = Vec::with_capacity(digits.len() * bpd);
    let mut seen_one = false;
    for b in digits.bytes() {
        let d = match b {
            b'0'..=b'9' => (b - b'0') as u32,
            b'a'..=b'f' => (b - b'a') as u32 + 10,
            b'A'..=b'F' => (b - b'A') as u32 + 10,
            _ => return f64::NAN,
        };
        if d >= radix {
            return f64::NAN;
        }
        for shift in (0..bpd).rev() {
            let bit = ((d >> shift) & 1) as u8;
            if seen_one || bit == 1 {
                seen_one = true;
                bits.push(bit);
            }
        }
    }
    if bits.is_empty() {
        return 0.0;
    }
    let bit_len = bits.len();
    if bit_len > 1024 {
        return f64::INFINITY;
    }
    if bit_len <= 53 {
        let mut v = 0u64;
        for &bit in &bits {
            v = (v << 1) | u64::from(bit);
        }
        return v as f64;
    }
    let mut sig = 0u64;
    for &bit in &bits[..53] {
        sig = (sig << 1) | u64::from(bit);
    }
    let round_bit = bits[53];
    let sticky = bits[54..].iter().any(|&b| b != 0);
    if round_bit == 1 && (sticky || (sig & 1) == 1) {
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
    f64::from_bits((((exp2 as u64) + 1023) << 52) | (sig & 0x000f_ffff_ffff_ffff))
}

fn oracle_js_number(s: &str) -> f64 {
    let t = oracle_trim(s);
    if t.is_empty() {
        return 0.0;
    }
    if t == "Infinity" || t == "+Infinity" {
        return f64::INFINITY;
    }
    if t == "-Infinity" {
        return f64::NEG_INFINITY;
    }
    if let Some(rest) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return oracle_radix_bits_to_f64(rest, 4);
    }
    if let Some(rest) = t.strip_prefix("0o").or_else(|| t.strip_prefix("0O")) {
        return oracle_radix_bits_to_f64(rest, 3);
    }
    if let Some(rest) = t.strip_prefix("0b").or_else(|| t.strip_prefix("0B")) {
        return oracle_radix_bits_to_f64(rest, 1);
    }
    // ECMA-262 StrDecimalLiteral grammar check.
    let body = t
        .strip_prefix('+')
        .or_else(|| t.strip_prefix('-'))
        .unwrap_or(t);
    let (mant, exp_opt) = match body.find(['e', 'E']) {
        Some(idx) => (&body[..idx], Some(&body[idx + 1..])),
        None => (body, None),
    };
    let valid_mant = if let Some((a, b)) = mant.split_once('.') {
        (!a.is_empty() || !b.is_empty())
            && a.bytes().all(|c| c.is_ascii_digit())
            && b.bytes().all(|c| c.is_ascii_digit())
    } else {
        !mant.is_empty() && mant.bytes().all(|c| c.is_ascii_digit())
    };
    if !valid_mant {
        return f64::NAN;
    }
    if let Some(exp) = exp_opt {
        let exp_digits = exp
            .strip_prefix('+')
            .or_else(|| exp.strip_prefix('-'))
            .unwrap_or(exp);
        if exp_digits.is_empty() || !exp_digits.bytes().all(|c| c.is_ascii_digit()) {
            return f64::NAN;
        }
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

fn oracle_parse_int_prefix(s: &str, radix: i32) -> Option<i64> {
    let t = oracle_trim_start(s);
    let (neg, mut rest) = if let Some(r) = t.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = t.strip_prefix('+') {
        (false, r)
    } else {
        (false, t)
    };
    let (mut r, strip_hex) = if radix == 0 {
        (10u32, true)
    } else if (2..=36).contains(&radix) {
        (radix as u32, radix == 16)
    } else {
        return None;
    };
    if strip_hex && (rest.starts_with("0x") || rest.starts_with("0X")) {
        r = 16;
        rest = &rest[2..];
    }
    let end = rest
        .char_indices()
        .find(|&(_, ch)| !ch.is_ascii() || ch.to_digit(r).is_none())
        .map_or(rest.len(), |(idx, _)| idx);
    let digits = &rest[..end];
    if digits.is_empty() {
        return None;
    }
    let signed = if neg {
        format!("-{digits}")
    } else {
        digits.to_string()
    };
    i64::from_str_radix(&signed, r).ok()
}

fn oracle_parse_float_prefix(s: &str) -> Option<f64> {
    let t = oracle_trim_start(s);
    let (neg, body, sign_len) = if let Some(r) = t.strip_prefix('-') {
        (true, r, 1usize)
    } else if let Some(r) = t.strip_prefix('+') {
        (false, r, 1usize)
    } else {
        (false, t, 0usize)
    };
    if body.starts_with("Infinity") {
        return Some(if neg {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    let b = body.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let int_digits = i;
    let mut frac_digits = 0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let f_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        frac_digits = i - f_start;
    }
    if int_digits == 0 && frac_digits == 0 {
        return None;
    }
    let mut end = i;
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut e = i + 1;
        if e < b.len() && (b[e] == b'+' || b[e] == b'-') {
            e += 1;
        }
        let e_start = e;
        while e < b.len() && b[e].is_ascii_digit() {
            e += 1;
        }
        if e > e_start {
            end = e;
        }
    }
    t[..sign_len + end].parse::<f64>().ok()
}

/// Independent `Math.round` oracle via exact `i128` Euclidean division of `x + 0.5`.
fn oracle_js_round(x: f64) -> f64 {
    if x.is_nan() || x.is_infinite() || x == 0.0 {
        return x;
    }
    let bits = x.to_bits();
    let neg = (bits >> 63) != 0;
    let exp = (((bits >> 52) & 0x7ff) as i32) - 1023;
    if exp >= 52 {
        return x;
    }
    if exp < -1 {
        return if neg { -0.0 } else { 0.0 };
    }
    let mant = ((bits & 0x000f_ffff_ffff_ffff) | (1u64 << 52)) as i128;
    let signed_mant = if neg { -mant } else { mant };
    let frac_bits = (52 - exp) as u32; // in 1..=53
    let denom = 1i128 << (frac_bits + 1);
    let half = 1i128 << frac_bits;
    let rounded = (2 * signed_mant + half).div_euclid(denom);
    if rounded == 0 && neg {
        -0.0
    } else {
        rounded as f64
    }
}

/// Independent exact IEEE-754 `fmod` oracle via `u128` modular exponentiation.
fn pow2_mod_u128(mut exp: u32, m: u128) -> u128 {
    let mut res = 1u128 % m;
    let mut base = 2u128 % m;
    while exp > 0 {
        if (exp & 1) == 1 {
            res = (res * base) % m;
        }
        base = (base * base) % m;
        exp >>= 1;
    }
    res
}

fn oracle_js_mod(x: f64, y: f64) -> f64 {
    if x.is_nan() || y.is_nan() || x.is_infinite() || y == 0.0 {
        return f64::NAN;
    }
    if y.is_infinite() || x == 0.0 {
        return x;
    }
    let sign_bit = x.to_bits() & (1u64 << 63);
    let ax = x.abs();
    let ay = y.abs();
    if ax < ay {
        return x;
    }
    if ax == ay {
        return f64::from_bits(sign_bit);
    }
    let unpack = |v: f64| -> (u64, i32) {
        let b = v.to_bits();
        let re = ((b >> 52) & 0x7ff) as i32;
        let rm = b & 0x000f_ffff_ffff_ffff;
        if re == 0 {
            let lz = rm.leading_zeros() as i32;
            let sh = lz - 11;
            (rm << sh, -1074 - sh)
        } else {
            (rm | (1u64 << 52), re - 1075)
        }
    };
    let (mx, ex) = unpack(ax);
    let (my, ey) = unpack(ay);
    assert!(ex >= ey, "normalized |x| > |y| must have ex >= ey");
    let diff = (ex - ey) as u32;
    let rem = (u128::from(mx) * pow2_mod_u128(diff, u128::from(my))) % u128::from(my);
    if rem == 0 {
        return f64::from_bits(sign_bit);
    }
    let rem_u64 = rem as u64;
    let sh = (rem_u64.leading_zeros() as i32) - 11;
    let norm_m = rem_u64 << sh;
    let norm_e = ey - sh; // value = norm_m * 2^norm_e, with 2^52 <= norm_m < 2^53
    let biased = norm_e + 1075;
    let mag_bits = if biased > 0 {
        ((biased as u64) << 52) | (norm_m & 0x000f_ffff_ffff_ffff)
    } else {
        norm_m >> (1 - biased)
    };
    let exact = f64::from_bits(sign_bit | mag_bits);
    // Cross-check our u128 modular oracle against Rust's `%` too.
    assert_eq!(
        exact.to_bits(),
        (x % y).to_bits(),
        "internal oracle mismatch with Rust % for ({x:e}, {y:e})"
    );
    exact
}

fn canon_bits(x: f64) -> u64 {
    if x.is_nan() {
        0x7ff8_0000_0000_0000
    } else {
        x.to_bits()
    }
}

struct SplitMix64(u64);
impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn usize(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next() as usize) % (hi - lo + 1)
    }
}

// =============================================================================
// Guest harness
// =============================================================================

fn ba_prog() -> Prog {
    let src = r#"
import { bitsOf, fromBits } from "std/math";
import { byteAt, repeat } from "std/string";
import {
  isJsSpace, trimJs, trimJsStart, trimJsEnd,
  toJsString, jsNumber, parseIntPrefix, parseFloatPrefix,
  jsRound, jsMod
} from "std/js";

let LAST: string = "";
let WORK: string = "";

@host export function h_work_reset(): void {
  WORK = "";
}

@host export function h_work_push(s: string): void {
  WORK = WORK + s;
}

@host export function h_work_push_repeat(unit: string, count: i32): void {
  WORK = WORK + repeat(unit, count);
}

@host export function h_work_trim(): i32 {
  LAST = trimJs(WORK);
  return LAST.byteLength;
}

@host export function h_work_js_number(): u64 {
  return bitsOf(jsNumber(WORK));
}

@host export function h_work_parse_float_ok(): i32 {
  return parseFloatPrefix(WORK) === null ? 0 : 1;
}

@host export function h_work_parse_float_bits(): u64 {
  const v = parseFloatPrefix(WORK);
  return v === null ? 0u64 : bitsOf(v);
}

@host export function h_work_parse_int_ok(radix: i32): i32 {
  return parseIntPrefix(WORK, radix) === null ? 0 : 1;
}

@host export function h_work_parse_int_val(radix: i32): i64 {
  return parseIntPrefix(WORK, radix) ?? 0;
}

@host export function h_clear(): void {
  LAST = "";
  WORK = "";
}

@host export function h_last_word(word_idx: i32): u64 {
  const n = LAST.byteLength;
  const start = word_idx * 8;
  let w: u64 = 0u64;
  let k: i32 = 0;
  while (k < 8 && start + k < n) {
    w = w | ((byteAt(LAST, start + k) as u64) << ((k * 8) as u64));
    k++;
  }
  return w;
}

@host export function h_scan_all_unicode_spaces(): u64 {
  // Returns (count << 32) | (xor_hash & 0xffffffff) over all cp in 0..=0x110000
  let count: u64 = 0u64;
  let hash: u64 = 0u64;
  let cp: u32 = 0u32;
  while (cp <= 0x110000u32) {
    if (isJsSpace(cp)) {
      count = count + 1u64;
      hash = hash ^ ((cp as u64) *% 0x9e3779b1u64);
    }
    cp = cp +% 1u32;
  }
  if (isJsSpace(0xffff_ffffu32)) {
    count = count + 1u64;
  }
  return (count << 32u64) | (hash & 0xffff_ffffu64);
}

@host export function h_trim(s: string): i32 {
  LAST = trimJs(s);
  return LAST.byteLength;
}

@host export function h_trim_start(s: string): i32 {
  LAST = trimJsStart(s);
  return LAST.byteLength;
}

@host export function h_trim_end(s: string): i32 {
  LAST = trimJsEnd(s);
  return LAST.byteLength;
}

@host export function h_to_js_string(bits: u64): i32 {
  LAST = toJsString(fromBits(bits));
  return LAST.byteLength;
}

@host export function h_js_number(s: string): u64 {
  return bitsOf(jsNumber(s));
}

@host export function h_parse_int_default_ok(s: string): i32 {
  return parseIntPrefix(s) === null ? 0 : 1;
}

@host export function h_parse_int_default_val(s: string): i64 {
  return parseIntPrefix(s) ?? 0;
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
            fuel_per_call: 200_000_000,
            ..Limits::default()
        },
    )
}

fn call_i32(p: &mut Prog, f: &str, args: &[Value]) -> i32 {
    match p.call(f, args).into_iter().next().unwrap() {
        Value::I32(v) => v,
        other => panic!("expected I32 from {f}, got {other:?}"),
    }
}

fn call_i64(p: &mut Prog, f: &str, args: &[Value]) -> i64 {
    match p.call(f, args).into_iter().next().unwrap() {
        Value::I64(v) => v,
        other => panic!("expected I64 from {f}, got {other:?}"),
    }
}

fn call_u64(p: &mut Prog, f: &str, args: &[Value]) -> u64 {
    match p.call(f, args).into_iter().next().unwrap() {
        Value::I64(v) => v as u64,
        other => panic!("expected I64(u64) from {f}, got {other:?}"),
    }
}

fn read_last_str(p: &mut Prog, len: usize) -> String {
    let mut bytes = Vec::with_capacity(len);
    for w_idx in 0..len.div_ceil(8) {
        let w = call_u64(p, "h_last_word", &[Value::I32(w_idx as i32)]);
        for b in 0..8 {
            if bytes.len() < len {
                bytes.push(((w >> (b * 8)) & 0xff) as u8);
            }
        }
    }
    p.call("h_clear", &[]);
    String::from_utf8(bytes).expect("std/js must return valid UTF-8")
}

fn call_str(p: &mut Prog, f: &str, args: &[Value]) -> String {
    let len = call_i32(p, f, args) as usize;
    read_last_str(p, len)
}

// =============================================================================
// Attack 1: Exhaustive Unicode whitespace & UTF-8 boundary trimming
// =============================================================================

#[test]
fn ba_whitespace_exhaustive_unicode_and_utf8_boundaries() {
    let mut p = ba_prog();

    // Exhaustive scan over ALL 1,114,113 code points 0..=0x110000 plus u32::MAX.
    let got_packed = call_u64(&mut p, "h_scan_all_unicode_spaces", &[]);
    let mut want_hash = 0u64;
    for &cp in &JS_SPACES {
        want_hash ^= u64::from(cp).wrapping_mul(0x9e37_79b1);
    }
    let want_packed = ((JS_SPACES.len() as u64) << 32) | (want_hash & 0xffff_ffff);
    assert_eq!(
        got_packed, want_packed,
        "isJsSpace over 0..=0x110000 + u32::MAX disagreed with ECMA-262 25-codepoint table"
    );

    // UTF-8 trailing-byte collision traps: non-whitespace chars whose UTF-8 bytes
    // share trailing bytes (0x80..0x8A, 0x9F, 0xA0, 0xA8, 0xA9, 0xAF, 0xBF) with JS spaces.
    let traps = [
        "\u{0085}", // NEL (Rust is_whitespace=true, JS=false)
        "\u{180E}", // Mongolian Vowel Separator (removed from JS Zs in ES6)
        "\u{200B}", // Zero-width space
        "\u{200C}", // ZWNJ
        "\u{200D}", // ZWJ
        "\u{2060}", // Word joiner
        "\u{00E0}", // C3 A0 (ends in A0 like NBSP C2 A0)
        "\u{0420}", // D0 A0
        "\u{167F}", // E1 99 BF
        "\u{1681}", // E1 9A 81
        "\u{2027}", // E2 80 A7
        "\u{202A}", // E2 80 AA
        "\u{202E}", // E2 80 AE
        "\u{2030}", // E2 80 B0
        "\u{205E}", // E2 81 9E
        "\u{206F}", // E2 81 AF
        "\u{2FFF}", // E2 BF BF
        "\u{3001}", // E3 80 81
        "\u{FEFE}", // EF BB BE
        "\u{FFFF}", // EF BF BF
        "\u{10000}", // F0 90 80 80 (4-byte ending in 80 80)
        "\u{100A0}", // F0 90 82 A0
        "\u{1F600}", // F0 9F 98 80
        "\u{10FFFF}", // F4 8F BF BF
    ];
    for t in traps {
        for s in [
            t.to_string(),
            format!("\u{00A0}{t}\u{3000}"),
            format!("{t}\u{FEFF}"),
            format!("\u{2028}{t}"),
        ] {
            let arg = [Value::Str(s.clone())];
            assert_eq!(call_str(&mut p, "h_trim", &arg), oracle_trim(&s), "trimJs({s:?})");
            assert_eq!(
                call_str(&mut p, "h_trim_start", &arg),
                oracle_trim_start(&s),
                "trimJsStart({s:?})"
            );
            assert_eq!(
                call_str(&mut p, "h_trim_end", &arg),
                oracle_trim_end(&s),
                "trimJsEnd({s:?})"
            );
        }
    }
    p.finish();
}

// =============================================================================
// Attack 2: toJsString — powers of 2, exact midpoints, thresholds, seeded fuzz
// =============================================================================

#[test]
fn ba_to_js_string_powers_of_two_midpoints_and_thresholds() {
    let mut p = ba_prog();

    // Pinned ECMA-262 specification table checks (including prompt's exact cases).
    let pinned: [(f64, &str); 22] = [
        (f64::NAN, "NaN"),
        (f64::from_bits(0xfff8_0000_0000_0001), "NaN"),
        (0.0, "0"),
        (-0.0, "0"),
        (f64::INFINITY, "Infinity"),
        (f64::NEG_INFINITY, "-Infinity"),
        (0.1 + 0.2, "0.30000000000000004"),
        (5e-324, "5e-324"),
        (-5e-324, "-5e-324"),
        (f64::MAX, "1.7976931348623157e+308"),
        (-f64::MAX, "-1.7976931348623157e+308"),
        (1e21, "1e+21"),
        (999_999_999_999_999_999_999.0, "1e+21"), // rounds to 1e21 in binary64
        (f64::from_bits(1e21f64.to_bits() - 1), "999999999999999900000"),
        (1e20, "100000000000000000000"),
        (1e-6, "0.000001"),
        (f64::from_bits(1e-6f64.to_bits() - 1), "9.999999999999997e-7"),
        (1e-7, "1e-7"),
        ("9.999999999999999e-8".parse::<f64>().unwrap(), "1e-7"), // rounds to 1e-7 in binary64
        (f64::from_bits(1e-7f64.to_bits() - 1), "9.999999999999998e-8"),
        (2.0f64.powi(-24), "5.960464477539063e-8"),
        (-2.0f64.powi(-24), "-5.960464477539063e-8"),
    ];
    for (x, want) in pinned {
        let got = call_str(&mut p, "h_to_js_string", &[Value::I64(x.to_bits() as i64)]);
        assert_eq!(got, want, "pinned toJsString({x:e}) [{:#018x}]", x.to_bits());
    }

    // Sweep EVERY exact power of 2 in binary64 (subnormal and normal, + and -) and ±1 ULP.
    let mut vals: Vec<f64> = Vec::new();
    for exp in -1074i32..=1023 {
        let x = 2.0f64.powi(exp);
        let b = x.to_bits();
        for delta in -1i64..=1 {
            let v = f64::from_bits(b.wrapping_add_signed(delta));
            if v.is_finite() {
                vals.push(v);
                vals.push(-v);
            }
        }
    }

    // Construct exact decimal midpoints x = oddMant * 2^(-q - 1) across all q in 1..=24
    // where 2^(1+tz) <= 5^q and 2^52 <= oddMant * 2^tz < 2^53.
    let mut rng = SplitMix64(fuzz_seed::seed("ba_to_js_string", 0xba01_0002));
    for q in 1u32..=24 {
        let pow5 = 5u128.pow(q);
        for tz in 0u32..=52 {
            if (1u128 << (tz + 1)) > pow5 {
                break;
            }
            let lo = 1u64 << (52 - tz);
            let hi = (1u64 << (53 - tz)) - 1;
            let mut candidates = vec![lo | 1, hi | 1];
            if lo + 2 <= hi {
                candidates.push((lo + 2) | 1);
            }
            for _ in 0..8 {
                let span = (hi - lo) / 2 + 1;
                let pick = lo + ((rng.next() % span) * 2);
                candidates.push((pick | 1).min(hi));
            }
            for odd_mant in candidates {
                let mant = odd_mant << tz;
                let exp2 = -(q as i32) - 1 - (tz as i32);
                let biased = exp2 + 1075;
                if (1..2047).contains(&biased) {
                    let bits = ((biased as u64) << 52) | (mant & 0x000f_ffff_ffff_ffff);
                    let v = f64::from_bits(bits);
                    vals.push(v);
                    vals.push(-v);
                }
            }
        }
    }

    // Seeded random floats (uniform bit patterns + decimal-scale neighborhood fuzz).
    for _ in 0..1500 {
        vals.push(f64::from_bits(rng.next()));
    }
    for _ in 0..500 {
        let exp = (rng.next() % 40) as i32 - 12; // -12..=27
        let digits = 1_000_000_000_000_000u64 + (rng.next() % 9_000_000_000_000_000);
        if let Ok(v) = format!("{digits}e{}", exp - 15).parse::<f64>() {
            vals.push(v);
            vals.push(-v);
        }
    }

    let mut failures: Vec<String> = Vec::new();
    for (idx, x) in vals.into_iter().enumerate() {
        if idx > 0 && idx % 1500 == 0 {
            p.finish();
            p = ba_prog();
        }
        let got = call_str(&mut p, "h_to_js_string", &[Value::I64(x.to_bits() as i64)]);
        let res = std::panic::catch_unwind(|| assert_ecma262_number_to_string(x, &got));
        if let Err(e) = res {
            let msg = e
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_string()))
                .unwrap_or_else(|| "panic".to_string());
            failures.push(msg);
        }
    }
    p.finish();
    assert!(
        failures.is_empty(),
        "toJsString had {} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

// =============================================================================
// Attack 3: jsNumber — radix rounding boundaries, huge digits, seeded fuzz
// =============================================================================

#[test]
fn ba_js_number_adversarial_and_fuzz() {
    let mut p = ba_prog();

    let mut cases: Vec<String> = [
        "",
        "   ",
        "\u{00A0}1",
        "\u{FEFF}\u{3000}42\u{2028}",
        "\u{180E}1",
        "\u{0085}1",
        "\u{200B}1",
        "  0x1F  ",
        "0x",
        "0X",
        "0b",
        "0B",
        "0o",
        "0O",
        "1_000",
        "0x1_0",
        "0b1_0",
        "0o1_0",
        "+0x10",
        "-0x10",
        "+0o10",
        "-0o10",
        "+0b10",
        "-0b10",
        "Infinity",
        "+Infinity",
        "-Infinity",
        "infinity",
        "INFINITY",
        "Inf",
        "+inf",
        "-inf",
        "NaN",
        "+NaN",
        "-NaN",
        ".5",
        "5.",
        "+.5",
        "-.5",
        "+5.",
        "-5.",
        ".",
        "+.",
        "-.",
        ".e5",
        "5.e2",
        "1e",
        "1e+",
        "1e-",
        "1e+a",
        "010",
        "0777",
        "-0",
        "-0.0",
        "-.0",
        "-0.",
        "-0e0",
        "-0e999999999",
        "0e999999999",
        "1e99999999999999999999",
        "-1e99999999999999999999",
        "1e-99999999999999999999",
        "-1e-99999999999999999999",
        "1e+00000000000000000000000001",
        "1e-00000000000000000000000001",
        "0x1.5",
        "0x1p2",
        "0o78",
        "0b102",
        // Exact subnormal midpoint 2^-1075 (767 sig digits) -> 0.0 (ties to even),
        // and +1 ULP at digit 768 -> 5e-324.
        "2.4703282292062327208828439643411068618252990130716238221279284125033775363510437593264991818081799618989828234772285886546332835517796989819938739800539093906315035659515570226392290858392449105184435931802849936536152500319370457678249219365623669863658480757001585769269903706311928279558551332927834338409351978015531246597263579574622766465272827220056374006485499977096599470454020828166226237857393450736339007967761930577506740176324673600968951340535537458516661134223766678604162159680461914467291840300530057530849048765391711386591646239524912623653881879636239373280423891018672348497668235089863388587925628302755995657524455507255189313690836254779186948667994968324049705821028513185451396213837722826145437693412532098591327667236328125e-324",
        "2.47032822920623272088284396434110686182529901307162382212792841250337753635104375932649918180817996189898282347722858865463328355177969898199387398005390939063150356595155702263922908583924491051844359318028499365361525003193704576782492193656236698636584807570015857692699037063119282795585513329278343384093519780155312465972635795746227664652728272200563740064854999770965994704540208281662262378573934507363390079677619305775067401763246736009689513405355374585166611342237666786041621596804619144672918403005300575308490487653917113865916462395249126236538818796362393732804238910186723484976682350898633885879256283027559956575244555072551893136908362547791869486679949683240497058210285131854513962138377228261454376934125320985913276672363281251e-324",
        "-2.4703282292062327208828439643411068618252990130716238221279284125033775363510437593264991818081799618989828234772285886546332835517796989819938739800539093906315035659515570226392290858392449105184435931802849936536152500319370457678249219365623669863658480757001585769269903706311928279558551332927834338409351978015531246597263579574622766465272827220056374006485499977096599470454020828166226237857393450736339007967761930577506740176324673600968951340535537458516661134223766678604162159680461914467291840300530057530849048765391711386591646239524912623653881879636239373280423891018672348497668235089863388587925628302755995657524455507255189313690836254779186948667994968324049705821028513185451396213837722826145437693412532098591327667236328125e-324",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();

    // Targeted binary/octal/hex rounding boundaries crossing bits=53, 60..68, and 1024.
    // 2^1024 - 2^971 (f64::MAX), 2^1024 - 2^970 (halfway -> Inf), 2^1024 - 2^970 - 1 (f64::MAX)
    cases.push(format!("0b{}{}", "1".repeat(53), "0".repeat(971))); // f64::MAX
    cases.push(format!("0b{}1{}", "1".repeat(53), "0".repeat(970))); // halfway -> INF
    cases.push(format!("0b{}0{}", "1".repeat(53), "1".repeat(970))); // just below halfway -> f64::MAX
    cases.push(format!("0b1{}", "0".repeat(1023))); // 2^1023
    cases.push(format!("0b1{}", "0".repeat(1024))); // 2^1024 -> INF
    // Hex & octal crossing 64-bit accumulator boundary (bits 61, 62, 63, 64, 65) with sticky bit
    for bit_len in 53usize..=72 {
        for tail_kind in 0..4 {
            let mut bits = vec![0u8; bit_len];
            bits[0] = 1;
            // Make bit 52 odd or even and set round/sticky bits.
            if tail_kind >= 2 {
                bits[52] = 1;
            }
            if bit_len > 53 {
                bits[53] = 1;
            }
            if tail_kind % 2 == 1 && bit_len > 54 {
                bits[bit_len - 1] = 1;
            }
            let bin_str: String = bits.iter().map(|&b| (b'0' + b) as char).collect();
            cases.push(format!("0b{bin_str}"));
            // Encode exact same bit string in octal and hex!
            let pad3 = (3 - (bit_len % 3)) % 3;
            let mut oct = String::from("0o");
            let mut padded3 = vec![0u8; pad3];
            padded3.extend_from_slice(&bits);
            for ch in padded3.chunks(3) {
                let d = (ch[0] << 2) | (ch[1] << 1) | ch[2];
                oct.push((b'0' + d) as char);
            }
            cases.push(oct);
            let pad4 = (4 - (bit_len % 4)) % 4;
            let mut hex = String::from("0x");
            let mut padded4 = vec![0u8; pad4];
            padded4.extend_from_slice(&bits);
            for ch in padded4.chunks(4) {
                let d = (ch[0] << 3) | (ch[1] << 2) | (ch[2] << 1) | ch[3];
                hex.push(if d < 10 { b'0' + d } else { b'a' + d - 10 } as char);
            }
            cases.push(hex);
        }
    }

    // Seeded fuzz for jsNumber.
    let mut rng = SplitMix64(fuzz_seed::seed("ba_js_number", 0xba02_0003));
    for _ in 0..600 {
        let kind = rng.next() % 5;
        let s = match kind {
            0 => {
                // Random hex
                let len = rng.usize(1, 265);
                let mut out = String::from("0x");
                for _ in 0..len {
                    let d = (rng.next() % 16) as u8;
                    out.push(if d < 10 { b'0' + d } else { b'a' + d - 10 } as char);
                }
                out
            }
            1 => {
                // Random octal
                let len = rng.usize(1, 350);
                let mut out = String::from("0o");
                for _ in 0..len {
                    out.push((b'0' + (rng.next() % 8) as u8) as char);
                }
                out
            }
            2 => {
                // Random binary
                let len = rng.usize(1, 1030);
                let mut out = String::from("0b");
                for _ in 0..len {
                    out.push((b'0' + (rng.next() % 2) as u8) as char);
                }
                out
            }
            3 => {
                // Random valid decimal
                let sign = match rng.next() % 3 {
                    0 => "",
                    1 => "+",
                    _ => "-",
                };
                let n_int = rng.usize(0, 30);
                let n_frac = rng.usize(if n_int == 0 { 1 } else { 0 }, 30);
                let mut out = String::from(sign);
                for _ in 0..n_int {
                    out.push((b'0' + (rng.next() % 10) as u8) as char);
                }
                if n_frac > 0 || rng.next().is_multiple_of(2) {
                    out.push('.');
                    for _ in 0..n_frac {
                        out.push((b'0' + (rng.next() % 10) as u8) as char);
                    }
                }
                if rng.next().is_multiple_of(2) {
                    let exp = (rng.next() % 700) as i32 - 350;
                    out.push('e');
                    out.push_str(&exp.to_string());
                }
                out
            }
            _ => {
                // Random garbage
                let pool = b"0123456789abcdefgABCDEFGxXoObB+-._eE \t\n";
                let len = rng.usize(0, 20);
                let mut out = String::new();
                for _ in 0..len {
                    out.push(pool[rng.usize(0, pool.len() - 1)] as char);
                }
                out
            }
        };
        cases.push(s);
    }

    for (idx, s) in cases.iter().enumerate() {
        if idx > 0 && idx % 500 == 0 {
            p.finish();
            p = ba_prog();
        }
        let got = call_u64(&mut p, "h_js_number", &[Value::Str(s.clone())]);
        let want = canon_bits(oracle_js_number(s));
        assert_eq!(
            got, want,
            "jsNumber({s:?}): got {got:#018x} ({:e}), want {want:#018x} ({:e})",
            f64::from_bits(got),
            f64::from_bits(want)
        );
    }

    // Huge-digit decimal cases constructed inside guest (beyond HOST_PAYLOAD_MAX).
    // 1) "0." + 10000 zeros + "1e+10000" -> 0.1
    p.call("h_work_reset", &[]);
    p.call("h_work_push", &[Value::Str("0.".into())]);
    p.call("h_work_push_repeat", &[Value::Str("0".into()), Value::I32(10_000)]);
    p.call("h_work_push", &[Value::Str("1e+10000".into())]);
    assert_eq!(
        call_u64(&mut p, "h_work_js_number", &[]),
        0.1f64.to_bits(),
        "jsNumber(0.000..1e+10000)"
    );
    // 2) "1" + 10000 zeros + "e-10000" -> 1.0
    p.call("h_work_reset", &[]);
    p.call("h_work_push", &[Value::Str("1".into())]);
    p.call("h_work_push_repeat", &[Value::Str("0".into()), Value::I32(10_000)]);
    p.call("h_work_push", &[Value::Str("e-10000".into())]);
    assert_eq!(
        call_u64(&mut p, "h_work_js_number", &[]),
        1.0f64.to_bits(),
        "jsNumber(1000..e-10000)"
    );
    // 3) "1" + 20 zeros + "1" + 10000 zeros + "e-10021" -> 1.0 (triggers BigUint fallback!)
    p.call("h_work_reset", &[]);
    p.call("h_work_push", &[Value::Str("1".into())]);
    p.call("h_work_push_repeat", &[Value::Str("0".into()), Value::I32(20)]);
    p.call("h_work_push", &[Value::Str("1".into())]);
    p.call("h_work_push_repeat", &[Value::Str("0".into()), Value::I32(10_000)]);
    p.call("h_work_push", &[Value::Str("e-10021".into())]);
    assert_eq!(
        call_u64(&mut p, "h_work_js_number", &[]),
        1.0f64.to_bits(),
        "jsNumber(1 + 20 zeros + 1 + 10000 zeros + e-10021)"
    );
    // 4) "-0." + 10000 zeros + "1" -> -0.0
    p.call("h_work_reset", &[]);
    p.call("h_work_push", &[Value::Str("-0.".into())]);
    p.call("h_work_push_repeat", &[Value::Str("0".into()), Value::I32(10_000)]);
    p.call("h_work_push", &[Value::Str("1".into())]);
    assert_eq!(
        call_u64(&mut p, "h_work_js_number", &[]),
        (-0.0f64).to_bits(),
        "jsNumber(-0.000..1)"
    );
    // 5) "0x" + 10000 'f' + "g" -> NaN (must verify invalid trailing digit after cap!)
    p.call("h_work_reset", &[]);
    p.call("h_work_push", &[Value::Str("0x".into())]);
    p.call("h_work_push_repeat", &[Value::Str("f".into()), Value::I32(10_000)]);
    p.call("h_work_push", &[Value::Str("g".into())]);
    assert_eq!(
        call_u64(&mut p, "h_work_js_number", &[]),
        canon_bits(f64::NAN),
        "jsNumber(0xfff..g)"
    );

    p.call("h_clear", &[]);
    p.finish();
}

// =============================================================================
// Attack 4: parseIntPrefix & parseFloatPrefix
// =============================================================================

#[test]
fn ba_parse_int_and_parse_float_prefix() {
    let mut p = ba_prog();

    let int_cases = [
        "", "   ", "+", "-", "+ ", "- ", "0", "-0", "+0", "-000", "-0x0",
        "0x", "0X", "+0x", "-0x", "0x10", "-0x10", "+0x10", "0X1F", "0x 10", "00x10",
        "0b10", "0o10", "010", "08", "09", "1_000", "0x1_0", "1e5", "1e+5", "zz", "ZZ",
        "\u{00A0}-0x1aZZ", "\u{FEFF}\u{3000}+42px", "\u{180E}42", "\u{0085}42", "\u{200B}42",
        "9223372036854775807", "9223372036854775808", "-9223372036854775808", "-9223372036854775809",
        "9223372036854775807x", "-9223372036854775808x", "-9223372036854775809x",
        "0x7fffffffffffffff", "0x8000000000000000", "-0x8000000000000000", "-0x8000000000000001",
        "1y2p0ij32e8e7",  // i64::MAX in base 36
        "1y2p0ij32e8e8",  // i64::MAX + 1 in base 36
        "-1y2p0ij32e8e8", // i64::MIN in base 36
        "-1y2p0ij32e8e9", // i64::MIN - 1 in base 36
        "111111111111111111111111111111111111111111111111111111111111111", // 2^63 - 1 in base 2
        "-1000000000000000000000000000000000000000000000000000000000000000", // -2^63 in base 2
        "-1000000000000000000000000000000000000000000000000000000000000001", // -2^63 - 1 in base 2
    ];
    let radices = [i32::MIN, -16, -1, 0, 1, 2, 8, 10, 16, 36, 37, i32::MAX];
    for s in int_cases {
        // Default radix parameter (0)
        let got_def_ok = call_i32(&mut p, "h_parse_int_default_ok", &[Value::Str(s.into())]);
        match oracle_parse_int_prefix(s, 0) {
            None => assert_eq!(got_def_ok, 0, "parseIntPrefix({s:?}) default expected null"),
            Some(want) => {
                assert_eq!(got_def_ok, 1, "parseIntPrefix({s:?}) default expected Some({want})");
                let got_val = call_i64(&mut p, "h_parse_int_default_val", &[Value::Str(s.into())]);
                assert_eq!(got_val, want, "parseIntPrefix({s:?}) default");
            }
        }
        for rad in radices {
            let args = [Value::Str(s.into()), Value::I32(rad)];
            let got_ok = call_i32(&mut p, "h_parse_int_ok", &args);
            match oracle_parse_int_prefix(s, rad) {
                None => assert_eq!(got_ok, 0, "parseIntPrefix({s:?}, {rad}) expected null"),
                Some(want) => {
                    assert_eq!(got_ok, 1, "parseIntPrefix({s:?}, {rad}) expected Some({want})");
                    let got_val = call_i64(&mut p, "h_parse_int_val", &args);
                    assert_eq!(got_val, want, "parseIntPrefix({s:?}, {rad})");
                }
            }
        }
    }

    let float_cases = [
        "", "   ", "+", "-", ".", "+.", "-.", ".e1", "1e+", "1e-", "1e", "1e+x", "1e-x",
        "1.e", "1.e+", "1.e+1", "1.e-1x", "-.5x", "+.5x", "5.x", "Infinityx", "+Infinityx",
        "-Infinityx", "Inf", "Infin", "infinity", "INFINITY", "NaN", "-NaN",
        "0x10", "-0x10", "+0x10", "0b10", "0o10", "1_000", "12.34.56", "1e2e3",
        "-0", "-0px", "-0.0e+abc", "-1e-400x", "1e400x", "-1e400x",
        "\u{00A0}\u{FEFF}-.5e+2px", "\u{180E}1.5", "\u{0085}1.5", "\u{200B}1.5",
    ];
    for s in float_cases {
        let arg = [Value::Str(s.into())];
        let got_ok = call_i32(&mut p, "h_parse_float_ok", &arg);
        match oracle_parse_float_prefix(s) {
            None => assert_eq!(got_ok, 0, "parseFloatPrefix({s:?}) expected null"),
            Some(want) => {
                assert_eq!(got_ok, 1, "parseFloatPrefix({s:?}) expected Some({want:e})");
                let got_bits = call_u64(&mut p, "h_parse_float_bits", &arg);
                assert_eq!(
                    got_bits,
                    canon_bits(want),
                    "parseFloatPrefix({s:?}): got {got_bits:#018x}, want {:#018x}",
                    canon_bits(want)
                );
            }
        }
    }

    // Seeded fuzz for parseIntPrefix and parseFloatPrefix
    let mut rng = SplitMix64(fuzz_seed::seed("ba_parse_prefixes", 0xba03_0004));
    let alphabet = b"0123456789abcdefABCDEFxzXZ+-._eE Iinfy\t\n";
    for idx in 0..800 {
        if idx > 0 && idx % 400 == 0 {
            p.finish();
            p = ba_prog();
        }
        let len = rng.usize(0, 28);
        let mut s = String::new();
        if rng.next().is_multiple_of(4) {
            let cp = JS_SPACES[rng.usize(0, JS_SPACES.len() - 1)];
            s.push(char::from_u32(cp).unwrap());
        }
        for _ in 0..len {
            s.push(alphabet[rng.usize(0, alphabet.len() - 1)] as char);
        }
        let arg = [Value::Str(s.clone())];
        let got_pf = call_i32(&mut p, "h_parse_float_ok", &arg);
        match oracle_parse_float_prefix(&s) {
            None => assert_eq!(got_pf, 0, "fuzz parseFloatPrefix({s:?})"),
            Some(want) => {
                assert_eq!(got_pf, 1, "fuzz parseFloatPrefix({s:?})");
                let got_bits = call_u64(&mut p, "h_parse_float_bits", &arg);
                assert_eq!(got_bits, canon_bits(want), "fuzz parseFloatPrefix({s:?}) bits");
            }
        }
        for rad in [0, 2, 10, 16, 36] {
            let rargs = [Value::Str(s.clone()), Value::I32(rad)];
            let got_pi = call_i32(&mut p, "h_parse_int_ok", &rargs);
            match oracle_parse_int_prefix(&s, rad) {
                None => assert_eq!(got_pi, 0, "fuzz parseIntPrefix({s:?}, {rad})"),
                Some(want) => {
                    assert_eq!(got_pi, 1, "fuzz parseIntPrefix({s:?}, {rad})");
                    let got_val = call_i64(&mut p, "h_parse_int_val", &rargs);
                    assert_eq!(got_val, want, "fuzz parseIntPrefix({s:?}, {rad})");
                }
            }
        }
    }
    p.finish();
}

// =============================================================================
// Attack 5: jsRound & jsMod
// =============================================================================

#[test]
fn ba_js_round_and_js_mod_adversarial_and_fuzz() {
    let mut p = ba_prog();

    let mut round_xs: Vec<f64> = vec![
        0.0,
        -0.0,
        0.49999999999999994,
        0.5,
        0.5000000000000001,
        -0.49999999999999994,
        -0.5,
        -0.5000000000000001,
        -1.5,
        1.5,
        -2.5,
        2.5,
        5e-324,
        -5e-324,
        f64::MIN_POSITIVE,
        -f64::MIN_POSITIVE,
        (1u64 << 51) as f64 + 0.5,
        -((1u64 << 51) as f64 + 0.5),
        (1u64 << 52) as f64 - 0.5,
        -((1u64 << 52) as f64 - 0.5),
        (1u64 << 52) as f64,
        -((1u64 << 52) as f64),
        (1u64 << 52) as f64 + 1.0,
        -((1u64 << 52) as f64 + 1.0),
        (1u64 << 53) as f64,
        -((1u64 << 53) as f64),
        f64::MAX,
        f64::MIN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        f64::from_bits(0xfff8_0000_0000_abcd),
    ];
    for anchor in [-2.5f64, -1.5, -1.0, -0.5, 0.5, 1.0, 1.5, 2.5, 4503599627370495.5, -4503599627370495.5] {
        let b = anchor.to_bits();
        for d in -3i64..=3 {
            round_xs.push(f64::from_bits(b.wrapping_add_signed(d)));
        }
    }
    let mut rng = SplitMix64(fuzz_seed::seed("ba_js_round_mod", 0xba04_0005));
    for _ in 0..1500 {
        round_xs.push(f64::from_bits(rng.next()));
        let exp = (rng.next() % 56) as i32 - 3; // -3..=52
        let base = 2.0f64.powi(exp);
        let frac = ((rng.next() % 1024) as f64) / 1024.0;
        let v = base + frac;
        round_xs.push(v);
        round_xs.push(-v);
    }
    for x in round_xs {
        let got = call_u64(&mut p, "h_js_round", &[Value::I64(x.to_bits() as i64)]);
        let want = canon_bits(oracle_js_round(x));
        assert_eq!(
            got, want,
            "jsRound({x:e} [{:#018x}]): got {got:#018x}, want {want:#018x}",
            x.to_bits()
        );
    }

    // jsMod: huge exponent gaps, subnormals, exact multiples, sign/zero/Inf/NaN matrix.
    let mod_specials = [
        0.0,
        -0.0,
        5e-324,
        -5e-324,
        f64::from_bits(3),
        f64::MIN_POSITIVE,
        -f64::MIN_POSITIVE,
        f64::from_bits(f64::MIN_POSITIVE.to_bits() + 1),
        0.1,
        -0.1,
        1.0,
        -1.0,
        2.0,
        -2.0,
        3.0,
        -3.0,
        1.0 + f64::EPSILON,
        1e300,
        -1e300,
        1e-300,
        f64::MAX,
        -f64::MAX,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ];
    for &a in &mod_specials {
        for &b in &mod_specials {
            let got = call_u64(
                &mut p,
                "h_js_mod",
                &[Value::I64(a.to_bits() as i64), Value::I64(b.to_bits() as i64)],
            );
            let want = canon_bits(oracle_js_mod(a, b));
            assert_eq!(
                got, want,
                "jsMod({a:e} [{:#018x}], {b:e} [{:#018x}]): got {got:#018x}, want {want:#018x}",
                a.to_bits(),
                b.to_bits()
            );
        }
    }
    for _ in 0..800 {
        let a = f64::from_bits(rng.next());
        let b = f64::from_bits(rng.next());
        let got = call_u64(
            &mut p,
            "h_js_mod",
            &[Value::I64(a.to_bits() as i64), Value::I64(b.to_bits() as i64)],
        );
        let want = canon_bits(oracle_js_mod(a, b));
        assert_eq!(
            got, want,
            "fuzz jsMod({a:e} [{:#018x}], {b:e} [{:#018x}])",
            a.to_bits(),
            b.to_bits()
        );
    }
    p.finish();
}

// =============================================================================
// Attack 6: Fuel linearity under hostile large inputs (incl. BigUint path)
// =============================================================================

#[test]
fn ba_fuel_linearity_hostile_shapes() {
    let mut p = ba_prog();

    // 1. Long decimal triggering BigUint fallback (200 vs 8000 digits, 40x length)
    let mut bench_big_dec = |zeros: i32| -> u64 {
        p.call("h_work_reset", &[]);
        p.call("h_work_push", &[Value::Str("1".into())]);
        p.call("h_work_push_repeat", &[Value::Str("2".into()), Value::I32(25)]);
        p.call("h_work_push_repeat", &[Value::Str("0".into()), Value::I32(zeros)]);
        p.call("h_work_push", &[Value::Str(format!("e-{}", zeros + 25))]);
        let bits = call_u64(&mut p, "h_work_js_number", &[]);
        let fuel = p.rt.last_fuel_used();
        assert_eq!(bits, 1.2222222222222223f64.to_bits(), "big decimal value");
        fuel
    };
    let b200 = bench_big_dec(200);
    let b8k = bench_big_dec(8000);
    assert!(
        b8k < b200 * 60,
        "jsNumber BigUint path not linear: 200={b200}, 8000={b8k}"
    );

    // 2. parseFloatPrefix with 200 vs 8000 digits followed by broken exponent "e+"
    let mut bench_pf_bad_exp = |digits: i32| -> u64 {
        p.call("h_work_reset", &[]);
        p.call("h_work_push", &[Value::Str("0.".into())]);
        p.call("h_work_push_repeat", &[Value::Str("0".into()), Value::I32(digits)]);
        p.call("h_work_push", &[Value::Str("1e+xyz".into())]);
        let ok = call_i32(&mut p, "h_work_parse_float_ok", &[]);
        let fuel = p.rt.last_fuel_used();
        assert_eq!(ok, 1, "parseFloatPrefix with broken exponent must still parse prefix");
        fuel
    };
    let pf200 = bench_pf_bad_exp(200);
    let pf8k = bench_pf_bad_exp(8000);
    assert!(
        pf8k < pf200 * 60,
        "parseFloatPrefix not linear: 200={pf200}, 8000={pf8k}"
    );

    // 3. parseIntPrefix with 200 vs 8000 leading zeros + valid hex
    let mut bench_pi_zeros = |zeros: i32| -> u64 {
        p.call("h_work_reset", &[]);
        p.call("h_work_push", &[Value::Str("0x".into())]);
        p.call("h_work_push_repeat", &[Value::Str("0".into()), Value::I32(zeros)]);
        p.call("h_work_push", &[Value::Str("7f".into())]);
        let v = call_i64(&mut p, "h_work_parse_int_val", &[Value::I32(0)]);
        let fuel = p.rt.last_fuel_used();
        assert_eq!(v, 0x7f, "parseIntPrefix hex leading zeros");
        fuel
    };
    let pi200 = bench_pi_zeros(200);
    let pi8k = bench_pi_zeros(8000);
    assert!(
        pi8k < pi200 * 60,
        "parseIntPrefix not linear: 200={pi200}, 8000={pi8k}"
    );

    p.call("h_clear", &[]);
    p.finish();
}

// =============================================================================
// Attack 7: hard-coded anchor table of known JavaScript results (no oracle code)
// =============================================================================

#[test]
fn ba_hardcoded_javascript_anchor_table() {
    let mut p = ba_prog();
    let nan = f64::NAN;
    let inf = f64::INFINITY;

    // jsNumber: (input, expected). Each expected value is the result of the same expression in JS.
    let js_number: Vec<(String, f64)> = vec![
        ("  0x1F  ".into(), 31.0),
        ("0x".into(), nan),
        ("0b".into(), nan),
        ("1_000".into(), nan),
        ("+0x10".into(), nan),
        ("-0x10".into(), nan),
        ("infinity".into(), nan),
        ("Infinity".into(), inf),
        ("-Infinity".into(), -inf),
        ("1e".into(), nan),
        (".".into(), nan),
        (".5".into(), 0.5),
        ("5.".into(), 5.0),
        (String::new(), 0.0),
        (" \t\n\u{a0}\u{feff} ".into(), 0.0),
        (" 1\u{feff}".into(), 1.0),
        ("\u{85} 1".into(), nan),
        ("\u{180e}1".into(), nan),
        ("1e99999999999999999999".into(), inf),
        ("-1e99999999999999999999".into(), -inf),
        ("1e-99999999999999999999".into(), 0.0),
    ];
    for (s, want) in &js_number {
        let got = call_u64(&mut p, "h_js_number", &[Value::Str(s.clone())]);
        assert_eq!(got, canon_bits(*want), "jsNumber({:?}...)", s.chars().take(30).collect::<String>());
    }

    // Long inputs are assembled inside the guest (host payloads are capped): parts of (unit, repeat).
    let long_cases: [(&[(&str, i32)], f64); 5] = [
        (&[("0e", 1), ("9", 5000)], 0.0),
        (&[("1e", 1), ("9", 5000)], inf),
        (&[("1e-", 1), ("9", 5000)], 0.0),
        (&[("0.", 1), ("0", 5000), ("1e5001", 1)], 1.0),
        (&[("9", 5000), ("e-5000", 1)], 1.0),
    ];
    for (parts, want) in long_cases {
        p.call("h_work_reset", &[]);
        for &(unit, count) in parts {
            p.call("h_work_push_repeat", &[Value::Str(unit.into()), Value::I32(count)]);
        }
        let got = call_u64(&mut p, "h_work_js_number", &[]);
        assert_eq!(got, canon_bits(want), "jsNumber long case {parts:?}");
        // parseFloatPrefix must agree on the same text (it is a valid StrDecimalLiteral).
        assert_eq!(call_i32(&mut p, "h_work_parse_float_ok", &[]), 1, "parseFloatPrefix long case {parts:?}");
        assert_eq!(call_u64(&mut p, "h_work_parse_float_bits", &[]), canon_bits(want), "parseFloatPrefix long case {parts:?}");
    }

    // parseIntPrefix: (input, radix, expected or null).
    let parse_int: [(&str, i32, Option<i64>); 14] = [
        ("0x10", 16, Some(16)),
        ("0x10", 10, Some(0)),
        ("0x10", 0, Some(16)),
        ("10", 0, Some(10)),
        ("10", 1, None),
        ("10", 37, None),
        ("0x", 16, None),
        ("0x", 0, None),
        ("-0", 10, Some(0)),
        ("  \u{feff}-12abc", 10, Some(-12)),
        ("zz", 36, Some(1295)),
        ("9223372036854775807", 10, Some(i64::MAX)),
        ("9223372036854775808", 10, None),
        ("-9223372036854775808", 10, Some(i64::MIN)),
    ];
    for (s, radix, want) in parse_int {
        let args = [Value::Str(s.into()), Value::I32(radix)];
        let ok = call_i32(&mut p, "h_parse_int_ok", &args);
        match want {
            None => assert_eq!(ok, 0, "parseIntPrefix({s:?}, {radix}) must be null"),
            Some(v) => {
                assert_eq!(ok, 1, "parseIntPrefix({s:?}, {radix}) must not be null");
                assert_eq!(call_i64(&mut p, "h_parse_int_val", &args), v, "parseIntPrefix({s:?}, {radix})");
            }
        }
    }
    // A 2000-digit radix-36 string must give null (documented: overflow of i64), never trap.
    p.call("h_work_reset", &[]);
    p.call("h_work_push_repeat", &[Value::Str("z".into()), Value::I32(2000)]);
    assert_eq!(call_i32(&mut p, "h_work_parse_int_ok", &[Value::I32(36)]), 0, "overflowing radix-36 string");

    // parseFloatPrefix: (input, expected or null).
    let parse_float: Vec<(String, Option<f64>)> = vec![
        ("1e+".into(), Some(1.0)),
        ("-.5x".into(), Some(-0.5)),
        ("Infinityx".into(), Some(inf)),
        ("-Infinity".into(), Some(-inf)),
        ("infinity".into(), None),
        (".e5".into(), None),
        ("1e99999999999999999999".into(), Some(inf)),
        ("1e-99999999999999999999x".into(), Some(0.0)),
    ];
    for (s, want) in &parse_float {
        let arg = [Value::Str(s.clone())];
        let ok = call_i32(&mut p, "h_parse_float_ok", &arg);
        let short: String = s.chars().take(30).collect();
        match want {
            None => assert_eq!(ok, 0, "parseFloatPrefix({short:?}...) must be null"),
            Some(v) => {
                assert_eq!(ok, 1, "parseFloatPrefix({short:?}...) must not be null");
                assert_eq!(call_u64(&mut p, "h_parse_float_bits", &arg), canon_bits(*v), "parseFloatPrefix({short:?}...)");
            }
        }
    }

    // jsRound: Math.round results.
    let round: [(f64, f64); 9] = [
        (0.49999999999999994, 0.0),
        (-0.5, -0.0),
        (-2.5, -2.0),
        (2.5, 3.0),
        (-0.49999999999999994, -0.0),
        (4_503_599_627_370_497.0, 4_503_599_627_370_497.0),
        (-9_007_199_254_740_992.0, -9_007_199_254_740_992.0),
        (4_503_599_627_370_495.5, 4_503_599_627_370_496.0),
        (-0.0, -0.0),
    ];
    for (x, want) in round {
        let got = call_u64(&mut p, "h_js_round", &[Value::I64(x.to_bits() as i64)]);
        assert_eq!(got, want.to_bits(), "Math.round({x:e})");
    }

    // jsMod: x % y.
    let modulo: [(f64, f64, f64); 9] = [
        (-1.0, 1.0, -0.0),
        (1.0, inf, 1.0),
        (inf, 1.0, nan),
        (1.0, 0.0, nan),
        (-0.0, 5.0, -0.0),
        (5.5, 2.0, 1.5),
        (-5.5, 2.0, -1.5),
        (5.0, -3.0, 2.0),
        (1e308, 3.0, 1e308 % 3.0),
    ];
    for (x, y, want) in modulo {
        let got = call_u64(&mut p, "h_js_mod", &[Value::I64(x.to_bits() as i64), Value::I64(y.to_bits() as i64)]);
        assert_eq!(got, canon_bits(want), "{x:e} % {y:e}");
    }
    p.finish();
}
