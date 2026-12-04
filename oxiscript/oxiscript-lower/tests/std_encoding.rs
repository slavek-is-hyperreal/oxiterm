//! End-to-end tests, independent differential reference checks, `std-preview` vector
//! cross-checks, adversarial/hostile inputs, and linear-fuel tests for `std/encoding`.
#![allow(clippy::pedantic)]

mod common;
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

use common::{run_log, Prog};
use oxiscript_runtime::{Limits, Value};

// -----------------------------------------------------------------------------
// Independent Rust reference implementations (deliberately different algorithms)
// -----------------------------------------------------------------------------

const REF_STD_ALPHA: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const REF_URL_ALPHA: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Bit-queue Base64 encoder (independent from OxiScript's 3-byte quantum logic).
fn ref_b64_encode(bytes: &[u8], url_safe: bool, padded: bool) -> String {
    let alpha = if url_safe { REF_URL_ALPHA } else { REF_STD_ALPHA };
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for &b in bytes {
        acc = (acc << 8) | (b as u32);
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            out.push(alpha[((acc >> bits) & 0x3f) as usize]);
        }
    }
    if bits > 0 {
        out.push(alpha[((acc << (6 - bits)) & 0x3f) as usize]);
        if padded {
            let rem_chars = if bits == 2 { 2 } else { 1 };
            for _ in 0..rem_chars {
                out.push(b'=');
            }
        }
    }
    String::from_utf8(out).unwrap()
}

fn ref_b64_val(b: u8, url_safe: bool) -> Option<u32> {
    let alpha = if url_safe { REF_URL_ALPHA } else { REF_STD_ALPHA };
    alpha.iter().position(|&c| c == b).map(|i| i as u32)
}

/// Bit-queue Base64 decoder enforcing strict RFC 4648 length, padding, and zero trailing bits.
fn ref_b64_decode(s: &str, url_safe: bool, padded: bool) -> Option<Vec<u8>> {
    let raw = s.as_bytes();
    if raw.is_empty() {
        return Some(Vec::new());
    }
    let data = if padded {
        if raw.len() % 4 != 0 {
            return None;
        }
        if raw.ends_with(b"==") {
            &raw[..raw.len() - 2]
        } else if raw.ends_with(b"=") {
            &raw[..raw.len() - 1]
        } else {
            raw
        }
    } else {
        if raw.len() % 4 == 1 {
            return None;
        }
        raw
    };
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for &b in data {
        let v = ref_b64_val(b, url_safe)?;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    // RFC 4648 §3.5: non-zero pad bits are rejected.
    if bits > 0 && (acc & ((1u32 << bits) - 1)) != 0 {
        return None;
    }
    Some(out)
}

fn ref_hex_encode(bytes: &[u8], upper: bool) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        let hi = char::from_digit((b >> 4) as u32, 16).unwrap();
        let lo = char::from_digit((b & 0x0f) as u32, 16).unwrap();
        if upper {
            s.push(hi.to_ascii_uppercase());
            s.push(lo.to_ascii_uppercase());
        } else {
            s.push(hi);
            s.push(lo);
        }
    }
    s
}

fn ref_hex_decode(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    if bytes.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

fn ref_utf8_to_utf16_offset(s: &str, byte_off: i32) -> Option<i32> {
    if byte_off < 0 || (byte_off as usize) > s.len() {
        return None;
    }
    let idx = byte_off as usize;
    if !s.is_char_boundary(idx) {
        return None;
    }
    Some(s[..idx].encode_utf16().count() as i32)
}

fn ref_utf16_to_utf8_offset(s: &str, u16_off: i32) -> Option<i32> {
    if u16_off < 0 {
        return None;
    }
    let target = u16_off as usize;
    let mut acc = 0usize;
    for (byte_idx, ch) in s.char_indices() {
        if acc == target {
            return Some(byte_idx as i32);
        }
        acc += ch.len_utf16();
        if acc > target {
            return None;
        }
    }
    if acc == target {
        Some(s.len() as i32)
    } else {
        None
    }
}

// -----------------------------------------------------------------------------
// Unit & edge-case tests (run_log exercises both Linked and Stub modes + 0 leaks)
// -----------------------------------------------------------------------------

#[test]
fn rfc4648_vectors_and_error_cases() {
    let src = r#"
import { Log } from "host:log";
import {
  base64Encode, base64Decode, base64UrlEncode, base64UrlDecode,
  hexEncode, hexDecode
} from "std/encoding";
import { fromUtf8 } from "std/string";
import { isErr } from "std/result";

function utf8Bytes(s: string): u8[] {
  const out: u8[] = [];
  for (const b of s.bytes()) {
    out.push(b);
  }
  return out;
}

function decText(r: Result<u8[], string>): string {
  switch (r.kind) {
    case "ok": {
      const s = fromUtf8(r.value);
      switch (s.kind) {
        case "ok": return s.value;
        case "err": return "BAD_UTF8";
      }
    }
    case "err":
      return "ERR";
  }
}

export function main(log: Log): void {
  // RFC 4648 Section 10 test vectors
  const vecs: string[] = ["", "f", "fo", "foo", "foob", "fooba", "foobar"];
  const stdOut: string[] = [];
  const stdNoPad: string[] = [];
  const hexLow: string[] = [];
  const hexUp: string[] = [];
  for (const v of vecs) {
    const b = utf8Bytes(v);
    stdOut.push(base64Encode(b));
    stdNoPad.push(base64Encode(b, false));
    hexLow.push(hexEncode(b));
    hexUp.push(hexEncode(b, true));
  }
  log.write(2, `b64=${stdOut[0]}|${stdOut[1]}|${stdOut[2]}|${stdOut[3]}|${stdOut[4]}|${stdOut[5]}|${stdOut[6]}`);
  log.write(2, `b64np=${stdNoPad[0]}|${stdNoPad[1]}|${stdNoPad[2]}|${stdNoPad[3]}|${stdNoPad[4]}|${stdNoPad[5]}|${stdNoPad[6]}`);
  log.write(2, `hexl=${hexLow[0]}|${hexLow[1]}|${hexLow[2]}|${hexLow[3]}|${hexLow[4]}|${hexLow[5]}|${hexLow[6]}`);
  log.write(2, `hexu=${hexUp[0]}|${hexUp[1]}|${hexUp[2]}|${hexUp[3]}|${hexUp[4]}|${hexUp[5]}|${hexUp[6]}`);

  // URL-safe vs standard alphabet differences (bytes 0xfb, 0xff, 0xbf -> "+/+/" vs "-_-_")
  const hi: u8[] = [0xfbu8, 0xffu8, 0xbfu8, 0x00u8];
  const sStd = base64Encode(hi);
  const sUrl = base64UrlEncode(hi);
  const sUrlNp = base64UrlEncode(hi, false);
  log.write(2, `url=${sStd}|${sUrl}|${sUrlNp}|${isErr(base64Decode(sUrl))}|${isErr(base64UrlDecode(sStd))}`);

  // Decode roundtrips
  log.write(2, `dec=${decText(base64Decode("Zm9vYmFy"))}|${decText(base64Decode("Zm9vYmE=", true))}|${decText(base64Decode("Zm9vYmE", false))}|${decText(hexDecode("666f6F626172"))}`);

  // Strict rejections: length, padding, whitespace, non-ASCII, non-zero trailing bits
  log.write(2, `bad_b64=${isErr(base64Decode("A"))},${isErr(base64Decode("AA"))},${isErr(base64Decode("AAA"))},${isErr(base64Decode("Zm9vYmE"))},${isErr(base64Decode("Zm9vYmE=", false))},${isErr(base64Decode("A==="))},${isErr(base64Decode("===="))},${isErr(base64Decode("AB=A"))},${isErr(base64Decode("AA=A"))},${isErr(base64Decode("=AAA"))},${isErr(base64Decode("AAAA===="))},${isErr(base64Decode("TW@u"))},${isErr(base64Decode("TWFu "))},${isErr(base64Decode("éééé"))},${isErr(base64Decode("SGj="))},${isErr(base64Decode("SGk", true))},${isErr(base64Decode("SGj", false))}`);
  log.write(2, `bad_hex=${isErr(hexDecode("0"))},${isErr(hexDecode("abc"))},${isErr(hexDecode("0x10"))},${isErr(hexDecode("+0"))},${isErr(hexDecode(" 00"))},${isErr(hexDecode("00 "))},${isErr(hexDecode("0g"))},${isErr(hexDecode("0G"))},${isErr(hexDecode("0/"))},${isErr(hexDecode("0:"))},${isErr(hexDecode("0@"))},${isErr(hexDecode("0`"))},${isErr(hexDecode("éé"))}`);
}
"#;
    run_log(
        src,
        &[
            "b64=|Zg==|Zm8=|Zm9v|Zm9vYg==|Zm9vYmE=|Zm9vYmFy",
            "b64np=|Zg|Zm8|Zm9v|Zm9vYg|Zm9vYmE|Zm9vYmFy",
            "hexl=|66|666f|666f6f|666f6f62|666f6f6261|666f6f626172",
            "hexu=|66|666F|666F6F|666F6F62|666F6F6261|666F6F626172",
            "url=+/+/AA==|-_-_AA==|-_-_AA|true|true",
            "dec=foobar|fooba|fooba|foobar",
            "bad_b64=true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true",
            "bad_hex=true,true,true,true,true,true,true,true,true,true,true,true,true",
        ],
    );
}

#[test]
fn utf16_surrogates_lossy_and_offset_conversions() {
    let src = r#"
import { Log } from "host:log";
import {
  utf16Length, utf16Units, fromUtf16, fromUtf16Lossy,
  utf8ToUtf16Offset, utf16ToUtf8Offset
} from "std/encoding";
import { isErr } from "std/result";
import { I32_MIN, I32_MAX } from "std/math";

function showRes(r: Result<string, string>): string {
  switch (r.kind) {
    case "ok": return r.value;
    case "err": return "ERR";
  }
}

function showOff(r: Result<i32, string>): string {
  switch (r.kind) {
    case "ok": return r.value.toString();
    case "err": return "ERR";
  }
}

export function main(log: Log): void {
  // Mixed 1-, 2-, 3-, 4-byte UTF-8 scalar values
  const s = "aé€😀";
  const units = utf16Units(s);
  log.write(2, `len=${s.byteLength},${utf16Length(s)},${units.length}`);
  log.write(2, `units=${units[0]},${units[1]},${units[2]},${units[3]},${units[4]}`);
  log.write(2, `rt=${showRes(fromUtf16(units))}|empty=${utf16Length("")},${utf16Units("").length},${showRes(fromUtf16([]))}`);

  // Lone surrogates: strict fromUtf16 rejects, fromUtf16Lossy replaces with U+FFFD
  const loneHigh: u16[] = [0xd800u16];
  const loneLow: u16[] = [0xdc00u16];
  const highThenAscii: u16[] = [0xd800u16, 65u16];
  const highThenPair: u16[] = [0xd800u16, 0xd83du16, 0xde00u16];
  const reversedPair: u16[] = [0xdc00u16, 0xd800u16];
  log.write(2, `strict=${isErr(fromUtf16(loneHigh))},${isErr(fromUtf16(loneLow))},${isErr(fromUtf16(highThenAscii))},${isErr(fromUtf16(highThenPair))},${isErr(fromUtf16(reversedPair))}`);
  log.write(2, `lossy=${fromUtf16Lossy(loneHigh)}|${fromUtf16Lossy(loneLow)}|${fromUtf16Lossy(highThenAscii)}|${fromUtf16Lossy(highThenPair)}|${fromUtf16Lossy(reversedPair)}`);

  // UTF-8 byte offsets <-> UTF-16 code-unit indices on "aé€😀" (bytes: 0..1 'a', 1..3 'é', 3..6 '€', 6..10 '😀')
  log.write(2, `u8to16=${showOff(utf8ToUtf16Offset(s, 0))},${showOff(utf8ToUtf16Offset(s, 1))},${showOff(utf8ToUtf16Offset(s, 2))},${showOff(utf8ToUtf16Offset(s, 3))},${showOff(utf8ToUtf16Offset(s, 4))},${showOff(utf8ToUtf16Offset(s, 6))},${showOff(utf8ToUtf16Offset(s, 7))},${showOff(utf8ToUtf16Offset(s, 10))},${showOff(utf8ToUtf16Offset(s, 11))},${showOff(utf8ToUtf16Offset(s, -1))},${showOff(utf8ToUtf16Offset(s, I32_MIN))},${showOff(utf8ToUtf16Offset(s, I32_MAX))}`);
  log.write(2, `u16to8=${showOff(utf16ToUtf8Offset(s, 0))},${showOff(utf16ToUtf8Offset(s, 1))},${showOff(utf16ToUtf8Offset(s, 2))},${showOff(utf16ToUtf8Offset(s, 3))},${showOff(utf16ToUtf8Offset(s, 4))},${showOff(utf16ToUtf8Offset(s, 5))},${showOff(utf16ToUtf8Offset(s, 6))},${showOff(utf16ToUtf8Offset(s, -1))},${showOff(utf16ToUtf8Offset(s, I32_MIN))},${showOff(utf16ToUtf8Offset(s, I32_MAX))}`);

  // Safe slicing using utf16ToUtf8Offset (prevents S5-R2-10 traps)
  const loRes = utf16ToUtf8Offset(s, 1);
  const hiRes = utf16ToUtf8Offset(s, 5);
  switch (loRes.kind) {
    case "ok":
      switch (hiRes.kind) {
        case "ok":
          log.write(2, `slice=${s.slice(loRes.value, hiRes.value)}`);
        case "err":
          log.write(2, "err");
      }
    case "err":
      log.write(2, "err");
  }
}
"#;
    run_log(
        src,
        &[
            "len=10,5,5",
            "units=97,233,8364,55357,56832",
            "rt=aé€😀|empty=0,0,",
            "strict=true,true,true,true,true",
            "lossy=\u{fffd}|\u{fffd}|\u{fffd}A|\u{fffd}😀|\u{fffd}\u{fffd}",
            "u8to16=0,1,ERR,2,ERR,3,ERR,5,ERR,ERR,ERR,ERR",
            "u16to8=0,1,3,6,ERR,10,ERR,ERR,ERR,ERR",
            "slice=é€😀",
        ],
    );
}

// -----------------------------------------------------------------------------
// Shared @host test harness for differential & hostile-input testing
// -----------------------------------------------------------------------------

const HARNESS_SRC: &str = r#"
import { Log } from "host:log";
import {
  base64Encode, base64Decode, base64UrlEncode, base64UrlDecode,
  hexEncode, hexDecode,
  utf16Length, utf16Units, fromUtf16, fromUtf16Lossy,
  utf8ToUtf16Offset, utf16ToUtf8Offset
} from "std/encoding";

let STAGED_BYTES: u8[] = [];
let STAGED_STR: string = "";
let STAGED_U16: u16[] = [];

@host export function clear_stage(): void {
  STAGED_BYTES = [];
  STAGED_STR = "";
  STAGED_U16 = [];
}

@host export function check_staged_bytes_eq(want: u8[]): i32 {
  if (STAGED_BYTES.length !== want.length) {
    return 0;
  }
  for (let i = 0; i < want.length; i++) {
    if (STAGED_BYTES[i] !== want[i]) {
      return 0;
    }
  }
  return 1;
}

@host export function check_staged_str_eq(want: string): i32 {
  return STAGED_STR === want ? 1 : 0;
}

@host export function check_staged_u16_eq(want_le: u8[]): i32 {
  if (STAGED_U16.length * 2 !== want_le.length) {
    return 0;
  }
  for (let i = 0; i < STAGED_U16.length; i++) {
    const u = STAGED_U16[i] as u32;
    const lo = (u & 255u32) as u8;
    const hi = ((u >> 8u32) & 255u32) as u8;
    if (want_le[i * 2] !== lo || want_le[i * 2 + 1] !== hi) {
      return 0;
    }
  }
  return 1;
}

@host export function stage_u16_le(le: u8[]): void {
  const out: u16[] = [];
  for (let i = 0; i + 1 < le.length; i += 2) {
    const lo = le[i] as u32;
    const hi = le[i + 1] as u32;
    out.push(((hi << 8u32) | lo) as u16);
  }
  STAGED_U16 = out;
}

@host export function run_b64_encode(b: u8[], url_safe: i32, padded: i32): i32 {
  const pad = padded !== 0;
  STAGED_STR = url_safe !== 0 ? base64UrlEncode(b, pad) : base64Encode(b, pad);
  return STAGED_STR.byteLength;
}

@host export function run_b64_decode(s: string, url_safe: i32, padded: i32): i32 {
  const pad = padded !== 0;
  const r = url_safe !== 0 ? base64UrlDecode(s, pad) : base64Decode(s, pad);
  switch (r.kind) {
    case "ok":
      STAGED_BYTES = r.value;
      return STAGED_BYTES.length;
    case "err":
      STAGED_BYTES = [];
      return -1;
  }
}

@host export function run_hex_encode(b: u8[], upper: i32): i32 {
  STAGED_STR = hexEncode(b, upper !== 0);
  return STAGED_STR.byteLength;
}

@host export function run_hex_decode(s: string): i32 {
  const r = hexDecode(s);
  switch (r.kind) {
    case "ok":
      STAGED_BYTES = r.value;
      return STAGED_BYTES.length;
    case "err":
      STAGED_BYTES = [];
      return -1;
  }
}

@host export function run_utf16_len(s: string): i32 {
  return utf16Length(s);
}

@host export function run_utf16_units(s: string): i32 {
  STAGED_U16 = utf16Units(s);
  return STAGED_U16.length;
}

@host export function run_from_utf16(lossy: i32): i32 {
  if (lossy !== 0) {
    STAGED_STR = fromUtf16Lossy(STAGED_U16);
    return STAGED_STR.byteLength;
  }
  const r = fromUtf16(STAGED_U16);
  switch (r.kind) {
    case "ok":
      STAGED_STR = r.value;
      return STAGED_STR.byteLength;
    case "err":
      STAGED_STR = "";
      return -1;
  }
}

@host export function run_u8_to_u16_off(s: string, byte_off: i32): i32 {
  const r = utf8ToUtf16Offset(s, byte_off);
  switch (r.kind) {
    case "ok": return r.value;
    case "err": return -1;
  }
}

@host export function run_u16_to_u8_off(s: string, u16_off: i32): i32 {
  const r = utf16ToUtf8Offset(s, u16_off);
  switch (r.kind) {
    case "ok": return r.value;
    case "err": return -1;
  }
}

// Guest-side large-buffer roundtrip check (bypasses 4 KiB host payload cap).
@host export function run_large_roundtrip(seed: i32, len: i32): i32 {
  const b: u8[] = [];
  for (let i = 0; i < len; i++) {
    b.push((((i *% 131) +% (seed *% 7) +% ((i >> 3) *% 17)) & 255) as u8);
  }
  const enc = base64Encode(b);
  const dec = base64Decode(enc);
  switch (dec.kind) {
    case "ok": {
      if (dec.value.length !== len) { return 1; }
      for (let i = 0; i < len; i++) {
        if (dec.value[i] !== b[i]) { return 2; }
      }
    }
    case "err": return 3;
  }
  const hx = hexEncode(b, false);
  const hxDec = hexDecode(hx);
  switch (hxDec.kind) {
    case "ok": {
      if (hxDec.value.length !== len) { return 4; }
      for (let i = 0; i < len; i++) {
        if (hxDec.value[i] !== b[i]) { return 5; }
      }
    }
    case "err": return 6;
  }
  // Check hash matches std-preview sumUnits on Base64 output.
  let h: u32 = 0u32;
  for (const ch of enc.bytes()) {
    h = (h *% 31u32) +% (ch as u32);
  }
  return h.wrapping<i32>();
}

@host export function run_large_utf16_roundtrip(len: i32): i32 {
  const units: u16[] = [];
  for (let i = 0; i < len; i++) {
    const m = i % 4;
    if (m === 0) {
      units.push((65 + (i % 26)) as u16);
    } else if (m === 1) {
      units.push(0x00e9u16);
    } else if (m === 2) {
      units.push(0x20acu16);
    } else {
      units.push(0xd83du16);
      units.push(0xde00u16);
    }
  }
  const s = fromUtf16(units);
  switch (s.kind) {
    case "ok": {
      const back = utf16Units(s.value);
      if (back.length !== units.length) { return 1; }
      for (let i = 0; i < units.length; i++) {
        if (back[i] !== units[i]) { return 2; }
      }
      if (utf16Length(s.value) !== units.length) { return 3; }
      return 0;
    }
    case "err": return 4;
  }
}

export function main(log: Log): void {
  log.write(2, "ready");
}
"#;

fn prog_default() -> Prog {
    Prog::from_wasm_limits(common::compile(HARNESS_SRC), Limits::default())
}

fn call_i32(p: &mut Prog, name: &str, args: &[Value]) -> i32 {
    match p.call(name, args).as_slice() {
        [Value::I32(x)] => *x,
        other => panic!("{name}: expected i32, got {other:?}"),
    }
}

fn u16_slice_to_le(units: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(units.len() * 2);
    for &u in units {
        out.push((u & 0xff) as u8);
        out.push((u >> 8) as u8);
    }
    out
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[test]
fn canonical_trailing_bits_exhaustive_and_std_preview_oracles() {
    let mut p = prog_default();

    // Exhaustive canonical check over all 64 alphabet chars in trailing positions
    for (url_safe, alpha) in [(false, REF_STD_ALPHA), (true, REF_URL_ALPHA)] {
        let uflag = if url_safe { 1 } else { 0 };
        for &c in alpha {
            let ch = c as char;
            for (input, padded) in [
                (format!("A{ch}=="), 1),
                (format!("AA{ch}="), 1),
                (format!("A{ch}"), 0),
                (format!("AA{ch}"), 0),
            ] {
                let want = ref_b64_decode(&input, url_safe, padded != 0);
                let got_len = call_i32(
                    &mut p,
                    "run_b64_decode",
                    &[Value::Str(input.clone()), Value::I32(uflag), Value::I32(padded)],
                );
                match want {
                    None => assert_eq!(got_len, -1, "accepted non-canonical/bad {input:?}"),
                    Some(wb) => {
                        assert_eq!(got_len, wb.len() as i32, "len mismatch on {input:?}");
                        assert_eq!(
                            call_i32(&mut p, "check_staged_bytes_eq", &[Value::Bytes(wb)]),
                            1,
                            "bytes mismatch on {input:?}"
                        );
                    }
                }
            }
        }
    }

    // Cross-check against std-preview/base64 DEC strings and large 40,001-byte generator
    let preview_b64_dec = [
        "", "AA==", "AAA=", "AAAA", "TWFu", "TWE=", "TQ==", "SGVsbG8gd29ybGQ=", "+/+/",
        "-_-_", "A===", "====", "AB=A", "AAA", "AAAAA", "A", "AA=A", "!!!!", "TW@u",
        "TWFu\n", "éééé", "AAAA😀", "a=bc", "=AAA", "AAAA====", "QUJD", "QUJDRA==",
        "QUJDREU=", "QUJDREVG", "I6YprA==",
        "fgGEB4oNkBOnKq0wsza5PNBT1lncX+Jl+Xz/ggWIC44ipSirLrE0t0s=",
        "2VzfYuVo624ChQiLDpEUlyuuMbQ3uj3AVNda3WDjZul9AIMGiQyPEqYprC+yNQ==",
        "NLc6vUDDRsld4GPmaexv8oYJjA+SFZgbrzK1OLs=",
        "jxKVGJseoSS4O75BxEfKTeFk52rtcPN2Co0Qkw==",
        "6m3wc/Z5/A==",
        "RchLzlHUV9pu8XT3ev2AA5canSCjJqkswEPGScxP0lXpbO8=",
        "2sj=", "zy==", "GBCi6zfqCK6g0NZJoOF+gh1pa8311Xr3", "brT7", "5NA=",
    ];
    for s in preview_b64_dec {
        let want = ref_b64_decode(s, false, true);
        let got_len = call_i32(
            &mut p,
            "run_b64_decode",
            &[Value::Str(s.to_string()), Value::I32(0), Value::I32(1)],
        );
        match want {
            None => assert_eq!(got_len, -1, "std-preview invalid base64 {s:?} must be Err"),
            Some(wb) => {
                assert_eq!(got_len, wb.len() as i32);
                assert_eq!(call_i32(&mut p, "check_staged_bytes_eq", &[Value::Bytes(wb)]), 1);
            }
        }
    }

    // Cross-check against std-preview/base64 large 40,001-byte fixture (with raised fuel)
    let mut p_big = Prog::from_wasm_limits(
        common::compile(HARNESS_SRC),
        Limits {
            fuel_per_call: 200_000_000,
            ..Limits::default()
        },
    );
    for (seed, len) in [(1, 0), (4, 1), (255, 255), (1000, 1000), (16383, 16383), (40001, 40001)] {
        let bytes: Vec<u8> = (0..len)
            .map(|i| (((i * 131) + (seed * 7) + ((i >> 3) * 17)) & 255) as u8)
            .collect();
        let ref_enc = ref_b64_encode(&bytes, false, true);
        let ref_hash = ref_enc
            .bytes()
            .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32)) as i32;
        let got_hash = call_i32(
            &mut p_big,
            "run_large_roundtrip",
            &[Value::I32(seed), Value::I32(len)],
        );
        assert_eq!(got_hash, ref_hash, "large base64+hex roundtrip seed={seed} len={len}");
    }
    p_big.call("clear_stage", &[]);
    p_big.finish();

    // Cross-check against std-preview/hex DEC vectors (strict RFC 4648 vs JS parseInt quirks)
    let preview_hex_dec = [
        "", "00", "ff", "FF", "aBcD", "0123456789abcdef", "0123456789ABCDEF0123456789abcdef",
        "abc", "0", "x", "invalid!", "  ", " +", " 0", "+0", "0x", "0X", "09", "0g",
        "😀", "a😀b", "éé", "cc", "d3Caec351E",
        "ee5FAD3fBEA41BcE2a3c0e0760AF81AFccfADc4BEEF8f6",
        "B7E633EA09142C46cd60Fbc1ABc75a03F0a9B8Ba32FC",
        "A999FCCa2af02aE06ee58207F51deE9f",
    ];
    for s in preview_hex_dec {
        let want = ref_hex_decode(s);
        let got_len = call_i32(&mut p, "run_hex_decode", &[Value::Str(s.to_string())]);
        match want {
            None => assert_eq!(got_len, -1, "invalid hex {s:?} must be Err"),
            Some(wb) => {
                assert_eq!(got_len, wb.len() as i32);
                assert_eq!(call_i32(&mut p, "check_staged_bytes_eq", &[Value::Bytes(wb)]), 1);
            }
        }
    }

    p.call("clear_stage", &[]);
    p.finish();
}

#[test]
fn differential_fuzz_base64_hex_utf16_and_offsets() {
    let mut p = Prog::from_wasm_limits(
        common::compile(HARNESS_SRC),
        Limits {
            fuel_per_call: 50_000_000,
            ..Limits::default()
        },
    );
    let mut rng = Rng(fuzz_seed::seed("std_encoding_diff_fuzz", 0x57d0_e4c0_d146_0001) | 1);

    // 1. Random byte buffers across all 4 Base64 modes + Hex lower/upper + mutations
    let mut lengths: Vec<usize> = (0..=32).collect();
    for _ in 0..250 {
        lengths.push(rng.below(2049) as usize);
    }
    for &len in &lengths {
        let mut bytes = Vec::with_capacity(len);
        for i in 0..len {
            if len == 256 && i < 256 {
                bytes.push(i as u8);
            } else {
                bytes.push((rng.next() & 0xff) as u8);
            }
        }

        for (url_safe, padded) in [(false, true), (false, false), (true, true), (true, false)] {
            let uflag = if url_safe { 1 } else { 0 };
            let pflag = if padded { 1 } else { 0 };
            let want_enc = ref_b64_encode(&bytes, url_safe, padded);
            let got_len = call_i32(
                &mut p,
                "run_b64_encode",
                &[Value::Bytes(bytes.clone()), Value::I32(uflag), Value::I32(pflag)],
            );
            assert_eq!(got_len, want_enc.len() as i32);
            assert_eq!(
                call_i32(&mut p, "check_staged_str_eq", &[Value::Str(want_enc.clone())]),
                1,
                "b64 encode mismatch len={len} url={url_safe} pad={padded}"
            );

            let dec_len = call_i32(
                &mut p,
                "run_b64_decode",
                &[Value::Str(want_enc.clone()), Value::I32(uflag), Value::I32(pflag)],
            );
            assert_eq!(dec_len, bytes.len() as i32);
            assert_eq!(
                call_i32(&mut p, "check_staged_bytes_eq", &[Value::Bytes(bytes.clone())]),
                1,
                "b64 decode roundtrip mismatch len={len}"
            );

            // Mutate encoded string and verify agreement with reference decoder
            if !want_enc.is_empty() {
                let mut mutated = want_enc.into_bytes();
                let idx = rng.below(mutated.len() as u64) as usize;
                let noise = [b'=', b'+', b'/', b'-', b'_', b' ', b'\n', b'!', b'A', b'Z'];
                mutated[idx] = noise[rng.below(noise.len() as u64) as usize];
                if let Ok(ms) = String::from_utf8(mutated) {
                    let want_m = ref_b64_decode(&ms, url_safe, padded);
                    let got_m = call_i32(
                        &mut p,
                        "run_b64_decode",
                        &[Value::Str(ms.clone()), Value::I32(uflag), Value::I32(pflag)],
                    );
                    match want_m {
                        None => assert_eq!(got_m, -1, "mutated {ms:?} accepted"),
                        Some(wb) => {
                            assert_eq!(got_m, wb.len() as i32);
                            assert_eq!(
                                call_i32(&mut p, "check_staged_bytes_eq", &[Value::Bytes(wb)]),
                                1
                            );
                        }
                    }
                }
            }
        }

        for upper in [false, true] {
            let want_hex = ref_hex_encode(&bytes, upper);
            let got_len = call_i32(
                &mut p,
                "run_hex_encode",
                &[Value::Bytes(bytes.clone()), Value::I32(if upper { 1 } else { 0 })],
            );
            assert_eq!(got_len, want_hex.len() as i32);
            assert_eq!(
                call_i32(&mut p, "check_staged_str_eq", &[Value::Str(want_hex.clone())]),
                1
            );
            let dec_len = call_i32(&mut p, "run_hex_decode", &[Value::Str(want_hex)]);
            assert_eq!(dec_len, bytes.len() as i32);
            assert_eq!(
                call_i32(&mut p, "check_staged_bytes_eq", &[Value::Bytes(bytes.clone())]),
                1
            );
        }
    }

    // 2. Random valid UTF-8 strings: UTF-16 length, units, roundtrip, and ALL offsets
    let boundary_cps: &[u32] = &[
        0x0000, 0x0041, 0x007f, 0x0080, 0x00e9, 0x07ff, 0x0800, 0x20ac, 0xd7ff, 0xe000,
        0xfffd, 0xffff, 0x10000, 0x1f600, 0x10ffff,
    ];
    for round in 0..150 {
        let mut s = String::new();
        if round == 0 {
            for &cp in boundary_cps {
                s.push(char::from_u32(cp).unwrap());
            }
        } else {
            let nchars = rng.below(120) as usize;
            for _ in 0..nchars {
                let cp = match rng.below(5) {
                    0 => rng.below(0x80) as u32,
                    1 => 0x80 + rng.below(0x800 - 0x80) as u32,
                    2 => {
                        let c = 0x800 + rng.below(0x10000 - 0x800) as u32;
                        if (0xd800..=0xdfff).contains(&c) { 0xfffd } else { c }
                    }
                    3 => 0x10000 + rng.below(0x100000) as u32,
                    _ => boundary_cps[rng.below(boundary_cps.len() as u64) as usize],
                };
                s.push(char::from_u32(cp).unwrap());
            }
        }
        let want_u16: Vec<u16> = s.encode_utf16().collect();
        assert_eq!(
            call_i32(&mut p, "run_utf16_len", &[Value::Str(s.clone())]),
            want_u16.len() as i32
        );
        assert_eq!(
            call_i32(&mut p, "run_utf16_units", &[Value::Str(s.clone())]),
            want_u16.len() as i32
        );
        assert_eq!(
            call_i32(&mut p, "check_staged_u16_eq", &[Value::Bytes(u16_slice_to_le(&want_u16))]),
            1
        );
        assert_eq!(call_i32(&mut p, "run_from_utf16", &[Value::I32(0)]), s.len() as i32);
        assert_eq!(
            call_i32(&mut p, "check_staged_str_eq", &[Value::Str(s.clone())]),
            1
        );

        // Check every byte offset in -1..=s.len()+1 and every UTF-16 offset in -1..=want_u16.len()+1
        for bo in -1..=(s.len() as i32 + 1) {
            let want = ref_utf8_to_utf16_offset(&s, bo).unwrap_or(-1);
            let got = call_i32(&mut p, "run_u8_to_u16_off", &[Value::Str(s.clone()), Value::I32(bo)]);
            assert_eq!(got, want, "utf8ToUtf16Offset({s:?}, {bo})");
        }
        for uo in -1..=(want_u16.len() as i32 + 1) {
            let want = ref_utf16_to_utf8_offset(&s, uo).unwrap_or(-1);
            let got = call_i32(&mut p, "run_u16_to_u8_off", &[Value::Str(s.clone()), Value::I32(uo)]);
            assert_eq!(got, want, "utf16ToUtf8Offset({s:?}, {uo})");
        }
    }

    // 3. Random u16[] sequences with surrogate-heavy bias (strict vs lossy)
    for _ in 0..400 {
        let n = rng.below(128) as usize;
        let mut units = Vec::with_capacity(n);
        for _ in 0..n {
            let u = match rng.below(5) {
                0 => (0xd800 + rng.below(0x400)) as u16, // high surrogate
                1 => (0xdc00 + rng.below(0x400)) as u16, // low surrogate
                2 => rng.below(0x80) as u16,
                3 => (0x80 + rng.below(0x780)) as u16,
                _ => (rng.next() & 0xffff) as u16,
            };
            units.push(u);
        }
        p.call("stage_u16_le", &[Value::Bytes(u16_slice_to_le(&units))]);

        let want_strict = String::from_utf16(&units).ok();
        let got_strict = call_i32(&mut p, "run_from_utf16", &[Value::I32(0)]);
        match want_strict {
            None => assert_eq!(got_strict, -1, "fromUtf16 accepted lone surrogate in {units:?}"),
            Some(ws) => {
                assert_eq!(got_strict, ws.len() as i32);
                assert_eq!(call_i32(&mut p, "check_staged_str_eq", &[Value::Str(ws)]), 1);
            }
        }

        let want_lossy = String::from_utf16_lossy(&units);
        let got_lossy = call_i32(&mut p, "run_from_utf16", &[Value::I32(1)]);
        assert_eq!(got_lossy, want_lossy.len() as i32);
        assert_eq!(
            call_i32(&mut p, "check_staged_str_eq", &[Value::Str(want_lossy)]),
            1
        );
    }

    p.call("clear_stage", &[]);
    p.finish();
}

#[test]
fn hostile_inputs_and_single_call_fuel_is_linear() {
    let mut p = prog_default();

    let fuel_of = |p: &mut Prog, f: &str, args: &[Value]| -> u64 {
        p.call(f, args);
        p.rt.last_fuel_used()
    };

    // Hostile max-payload (4000 bytes) inputs of each shape
    let b200 = vec![0xabu8; 200];
    let b3000 = vec![0xabu8; 3000];
    let b4000 = vec![0xabu8; 4000];
    let f_b64e_200 = fuel_of(&mut p, "run_b64_encode", &[Value::Bytes(b200.clone()), Value::I32(0), Value::I32(1)]);
    let f_b64e_4000 = fuel_of(&mut p, "run_b64_encode", &[Value::Bytes(b4000.clone()), Value::I32(0), Value::I32(1)]);
    assert!(f_b64e_4000 < f_b64e_200 * 30, "base64Encode not linear: 200={f_b64e_200}, 4000={f_b64e_4000}");

    let s_b64_200 = ref_b64_encode(&b200, false, true);
    let mut s_b64_4000_bad = ref_b64_encode(&b3000, false, true);
    // Put an invalid char at the very end so decoder scans all 4000 chars before rejecting
    s_b64_4000_bad.pop();
    s_b64_4000_bad.push('!');
    let f_b64d_200 = fuel_of(&mut p, "run_b64_decode", &[Value::Str(s_b64_200), Value::I32(0), Value::I32(1)]);
    let f_b64d_4000 = fuel_of(&mut p, "run_b64_decode", &[Value::Str(s_b64_4000_bad), Value::I32(0), Value::I32(1)]);
    assert!(f_b64d_4000 < f_b64d_200 * 30, "base64Decode not linear: 200={f_b64d_200}, 4000={f_b64d_4000}");

    let f_hexe_200 = fuel_of(&mut p, "run_hex_encode", &[Value::Bytes(b200), Value::I32(1)]);
    let f_hexe_4000 = fuel_of(&mut p, "run_hex_encode", &[Value::Bytes(b4000), Value::I32(1)]);
    assert!(f_hexe_4000 < f_hexe_200 * 30, "hexEncode not linear: 200={f_hexe_200}, 4000={f_hexe_4000}");

    let s_hex_200 = "ab".repeat(100);
    let mut s_hex_4000_bad = "ab".repeat(2000);
    s_hex_4000_bad.pop();
    s_hex_4000_bad.push('z');
    let f_hexd_200 = fuel_of(&mut p, "run_hex_decode", &[Value::Str(s_hex_200)]);
    let f_hexd_4000 = fuel_of(&mut p, "run_hex_decode", &[Value::Str(s_hex_4000_bad)]);
    assert!(f_hexd_4000 < f_hexd_200 * 30, "hexDecode not linear: 200={f_hexd_200}, 4000={f_hexd_4000}");

    // Hostile 4-byte emoji UTF-8 strings + offset checks at end
    let em200 = "😀".repeat(50); // 200 bytes
    let em4000 = "😀".repeat(1000); // 4000 bytes
    let f_u16u_200 = fuel_of(&mut p, "run_utf16_units", &[Value::Str(em200.clone())]);
    let f_u16u_4000 = fuel_of(&mut p, "run_utf16_units", &[Value::Str(em4000.clone())]);
    assert!(f_u16u_4000 < f_u16u_200 * 30, "utf16Units not linear: 200={f_u16u_200}, 4000={f_u16u_4000}");

    let f_off_200 = fuel_of(&mut p, "run_u8_to_u16_off", &[Value::Str(em200), Value::I32(200)]);
    let f_off_4000 = fuel_of(&mut p, "run_u8_to_u16_off", &[Value::Str(em4000), Value::I32(4000)]);
    assert!(f_off_4000 < f_off_200 * 30, "utf8ToUtf16Offset not linear: 200={f_off_200}, 4000={f_off_4000}");

    // 2000-unit lone surrogates decoded with lossy replacement (6000 UTF-8 bytes)
    let lone200 = vec![0xd800u16; 100];
    let lone2000 = vec![0xd800u16; 2000];
    p.call("stage_u16_le", &[Value::Bytes(u16_slice_to_le(&lone200))]);
    let f_lossy_200 = fuel_of(&mut p, "run_from_utf16", &[Value::I32(1)]);
    p.call("stage_u16_le", &[Value::Bytes(u16_slice_to_le(&lone2000))]);
    let f_lossy_2000 = fuel_of(&mut p, "run_from_utf16", &[Value::I32(1)]);
    assert!(f_lossy_2000 < f_lossy_200 * 30, "fromUtf16Lossy not linear: 100={f_lossy_200}, 2000={f_lossy_2000}");

    // Guest-side 20,000-element UTF-16 roundtrip and 40,000-byte Base64/Hex linear fuel check
    let mut p_big = Prog::from_wasm_limits(
        common::compile(HARNESS_SRC),
        Limits {
            fuel_per_call: 200_000_000,
            ..Limits::default()
        },
    );
    let f_u16_big = fuel_of(&mut p_big, "run_large_utf16_roundtrip", &[Value::I32(2000)]);
    assert_eq!(call_i32(&mut p_big, "run_large_utf16_roundtrip", &[Value::I32(2000)]), 0);
    let f_rt_2k = fuel_of(&mut p_big, "run_large_roundtrip", &[Value::I32(1), Value::I32(2000)]);
    let f_rt_40k = fuel_of(&mut p_big, "run_large_roundtrip", &[Value::I32(1), Value::I32(40000)]);
    assert!(f_rt_40k < f_rt_2k * 30, "40k guest roundtrip not linear: 2k={f_rt_2k}, 40k={f_rt_40k}");
    p_big.call("clear_stage", &[]);
    p_big.finish();

    eprintln!(
        "[std_encoding fuel] b64Enc(4k)={f_b64e_4000} b64DecBad(4k)={f_b64d_4000} hexEnc(4k)={f_hexe_4000} hexDecBad(4k)={f_hexd_4000} u16Units(4k)={f_u16u_4000} u8to16Off(4k)={f_off_4000} fromUtf16Lossy(2k)={f_lossy_2000} u16Rt(2k)={f_u16_big} rt(40k)={f_rt_40k}"
    );
    assert!(
        f_b64e_4000 < 2_000_000
            && f_b64d_4000 < 2_000_000
            && f_hexe_4000 < 2_000_000
            && f_hexd_4000 < 2_000_000
            && f_u16u_4000 < 2_000_000
            && f_off_4000 < 2_000_000
            && f_lossy_2000 < 2_000_000,
        "a single 4 KiB call consumed too much fuel"
    );

    p.call("clear_stage", &[]);
    p.finish();
}
