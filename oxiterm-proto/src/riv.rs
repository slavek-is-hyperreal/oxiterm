//! A small, bounded validator for `.riv` (Rive) files.
//!
//! A `.riv` file is untrusted input for a C++ runtime compiled to wasm in the browser (the vendored
//! `@rive-app/canvas`). This module is the gate in front of it: the server (and the browser's local
//! mode asset route) only ships a `.riv` that passes [`validate`]. It is deliberately small: it
//! checks the file *header* the way the runtime reads it (magic, version, property table of
//! contents) and the size, and nothing about the object stream, which the runtime itself rejects
//! when malformed. It never panics, never allocates and reads each header byte at most once; every
//! refusal is an [`RivError`].
//!
//! Layout (Rive runtime file format, major version 7):
//!
//! ```text
//! "RIVE"  major:varuint  minor:varuint  file_id:varuint
//! property keys: varuint*, terminated by 0
//! field types: 2 bits per key, 4 keys per little-endian u32 (ceil(n / 4) words)
//! objects: type_key:varuint, (property_key:varuint value)*, 0 ...
//! ```
//!
//! Besides validation it recovers the name of the first artboard when the body starts the way the
//! exporter writes it (Backboard, then the first Artboard with its name); that is only a label for
//! the terminal fallback and is `None` whenever the pattern does not match. The full object stream
//! is not walked here because that needs the runtime's per-property type table.

/// Largest `.riv` file the server ships (a Rive file is usually well under 1 MiB).
pub const MAX_RIV_BYTES: usize = 4 * 1024 * 1024;

/// The only major file-format version the vendored runtime (2.50.0) plays.
pub const SUPPORTED_MAJOR: u64 = 7;

/// Most property keys the table of contents may list (the runtime knows a few hundred).
pub const MAX_TOC_KEYS: usize = 4096;

/// `Backboard`'s type key: the first object of every exported file.
const TYPE_BACKBOARD: u64 = 23;
/// `Artboard`'s type key.
const TYPE_ARTBOARD: u64 = 1;
/// The `name` property of a component (an artboard is one).
const PROP_NAME: u64 = 4;
/// Longest artboard name kept for a label.
const MAX_LABEL_BYTES: usize = 64;

/// Why a file is not shipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RivError {
    /// More than [`MAX_RIV_BYTES`].
    TooLarge,
    /// Does not start with `RIVE`.
    BadMagic,
    /// A varuint longer than 10 bytes, or cut off.
    BadVarUint,
    /// A major version the runtime does not play.
    UnsupportedVersion,
    /// The property table of contents is cut off or has more than [`MAX_TOC_KEYS`] keys.
    BadToc,
    /// Nothing follows the header: no objects.
    NoObjects,
    /// The first object is not the `Backboard` every exported file starts with.
    NoBackboard,
}

impl std::fmt::Display for RivError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            RivError::TooLarge => "file larger than the .riv size cap",
            RivError::BadMagic => "not a Rive file (bad magic)",
            RivError::BadVarUint => "malformed varuint in the header",
            RivError::UnsupportedVersion => "unsupported Rive file version",
            RivError::BadToc => "malformed property table of contents",
            RivError::NoObjects => "no objects after the header",
            RivError::NoBackboard => "the body does not start with a Backboard",
        })
    }
}

impl std::error::Error for RivError {}

/// What the header says about a valid file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RivInfo {
    /// File-format major version (always [`SUPPORTED_MAJOR`]).
    pub major: u64,
    /// File-format minor version.
    pub minor: u64,
    /// The exporter's file id.
    pub file_id: u64,
    /// Number of property keys in the table of contents.
    pub toc_keys: usize,
    /// Offset of the first object.
    pub body_offset: usize,
    /// Name of the first artboard when recoverable (printable, at most 64 bytes).
    pub first_artboard: Option<String>,
}

/// Reads a LEB128 varuint of at most 10 bytes at `*pos`; `None` when cut off or too long. The
/// 10th byte may only carry the top bit of a `u64`.
fn varuint(b: &[u8], pos: &mut usize) -> Option<u64> {
    let mut v: u64 = 0;
    for i in 0..10u32 {
        let byte = *b.get(*pos)?;
        *pos += 1;
        let bits = u64::from(byte & 0x7f);
        if i == 9 && bits > 1 {
            return None;
        }
        v |= bits << (7 * i);
        if byte & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Validates `bytes` as a playable `.riv` file (size, magic, version, property table, at least
/// one object).
pub fn validate(bytes: &[u8]) -> Result<RivInfo, RivError> {
    if bytes.len() > MAX_RIV_BYTES {
        return Err(RivError::TooLarge);
    }
    if bytes.get(..4) != Some(b"RIVE".as_slice()) {
        return Err(RivError::BadMagic);
    }
    let mut pos = 4;
    let major = varuint(bytes, &mut pos).ok_or(RivError::BadVarUint)?;
    let minor = varuint(bytes, &mut pos).ok_or(RivError::BadVarUint)?;
    let file_id = varuint(bytes, &mut pos).ok_or(RivError::BadVarUint)?;
    if major != SUPPORTED_MAJOR {
        return Err(RivError::UnsupportedVersion);
    }
    let mut keys = 0usize;
    loop {
        let k = varuint(bytes, &mut pos).ok_or(RivError::BadToc)?;
        if k == 0 {
            break;
        }
        keys += 1;
        if keys > MAX_TOC_KEYS {
            return Err(RivError::BadToc);
        }
    }
    // Four 2-bit field types per little-endian u32 word.
    let table = keys.div_ceil(4) * 4;
    let body_offset = pos.checked_add(table).filter(|&o| o <= bytes.len()).ok_or(RivError::BadToc)?;
    if body_offset == bytes.len() {
        return Err(RivError::NoObjects);
    }
    // Every exported file starts with the Backboard object: a header followed by anything else
    // (a hand-made stub, a spliced file) is refused here instead of reaching the runtime.
    let mut at = body_offset;
    if varuint(bytes, &mut at) != Some(TYPE_BACKBOARD) {
        return Err(RivError::NoBackboard);
    }
    Ok(RivInfo { major, minor, file_id, toc_keys: keys, body_offset, first_artboard: first_artboard(bytes, body_offset) })
}

/// `true` when [`validate`] accepts `bytes`.
pub fn playable(bytes: &[u8]) -> bool {
    validate(bytes).is_ok()
}

/// The exporter writes `Backboard (23)`, an empty property list, then `Artboard (1)` whose first
/// property is the `name` string. Anything else: no label.
fn first_artboard(b: &[u8], mut pos: usize) -> Option<String> {
    if varuint(b, &mut pos)? != TYPE_BACKBOARD {
        return None;
    }
    if varuint(b, &mut pos)? != 0 {
        return None;
    }
    if varuint(b, &mut pos)? != TYPE_ARTBOARD {
        return None;
    }
    if varuint(b, &mut pos)? != PROP_NAME {
        return None;
    }
    let len = usize::try_from(varuint(b, &mut pos)?).ok().filter(|&l| l <= MAX_LABEL_BYTES)?;
    let raw = b.get(pos..pos.checked_add(len)?)?;
    let s = std::str::from_utf8(raw).ok()?;
    if s.is_empty() || s.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLES: [&str; 4] = ["light_switch.riv", "juice.riv", "death_knight.riv", "off_road_car.riv"];

    fn sample(name: &str) -> Vec<u8> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/assets/rive").join(name);
        std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    #[test]
    fn the_four_real_samples_validate_and_land_on_the_backboard() {
        for name in SAMPLES {
            let b = sample(name);
            let info = validate(&b).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(info.major, 7, "{name}");
            // The first object after the property table must be the Backboard: this pins the
            // "4 field types per u32" rule against real files.
            let mut p = info.body_offset;
            assert_eq!(varuint(&b, &mut p), Some(TYPE_BACKBOARD), "{name}: body does not start with a Backboard");
        }
    }

    #[test]
    fn simple_samples_expose_the_artboard_name() {
        assert_eq!(validate(&sample("juice.riv")).unwrap().first_artboard.as_deref(), Some("New Artboard"));
    }

    #[test]
    fn refusals() {
        assert_eq!(validate(b""), Err(RivError::BadMagic));
        assert_eq!(validate(b"RIV"), Err(RivError::BadMagic));
        assert_eq!(validate(b"RIVE"), Err(RivError::BadVarUint));
        assert_eq!(validate(b"RIVE\x06\x00\x01\x00\x00\x00\x00\x00\x17\x00"), Err(RivError::UnsupportedVersion));
        assert_eq!(validate(b"RIVE\x07\x00\x01"), Err(RivError::BadToc));
        // Table of contents promises 1 key but the field word is cut off.
        assert_eq!(validate(b"RIVE\x07\x00\x01\x05\x00\x01"), Err(RivError::BadToc));
        // Header only.
        assert_eq!(validate(b"RIVE\x07\x00\x01\x00"), Err(RivError::NoObjects));
        // A valid header whose body is not a Backboard: the repository's old toggle.riv stub.
        assert_eq!(validate(b"RIVE\x07\x00\x00\x00\x01\x02\x03\x04"), Err(RivError::NoBackboard));
        assert!(!playable(&std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/assets/toggle.riv")).unwrap()));
        // A 12-byte stub like the old examples/assets/toggle.riv is not a Rive file.
        assert!(!playable(b"RIVE-STUB-01"));
        // Eleven-byte varuint.
        assert_eq!(validate(b"RIVE\x07\x00\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\x01\x00\x00"), Err(RivError::BadVarUint));
    }

    #[test]
    fn size_cap() {
        let mut b = sample("light_switch.riv");
        b.resize(MAX_RIV_BYTES + 1, 0);
        assert_eq!(validate(&b), Err(RivError::TooLarge));
        b.truncate(MAX_RIV_BYTES);
        assert!(validate(&b).is_ok());
    }

    #[test]
    fn toc_key_count_is_bounded() {
        let mut b = b"RIVE\x07\x00\x01".to_vec();
        for _ in 0..=MAX_TOC_KEYS {
            b.push(0x05);
        }
        b.push(0);
        b.resize(b.len() + MAX_TOC_KEYS + 8, 1);
        assert_eq!(validate(&b), Err(RivError::BadToc));
    }

    /// Mutation fuzzing on the real samples (flips, byte sets, truncation, 0xff runs, splices,
    /// swaps): never a panic, and whatever is accepted is internally consistent. Pure random
    /// bytes would die at the magic check and test nothing.
    #[test]
    fn mutated_samples_never_panic_and_stay_consistent() {
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut accepted = 0u32;
        for name in SAMPLES {
            let base = sample(name);
            for _ in 0..20_000 {
                let mut b = base.clone();
                for _ in 0..(1 + next() % 4) {
                    let len = b.len().max(1) as u64;
                    match next() % 6 {
                        0 => {
                            let i = (next() % len) as usize;
                            if let Some(x) = b.get_mut(i) {
                                *x ^= 1 << (next() % 8);
                            }
                        }
                        1 => {
                            let i = (next() % len) as usize;
                            if let Some(x) = b.get_mut(i) {
                                *x = next() as u8;
                            }
                        }
                        2 => b.truncate((next() % len) as usize),
                        3 => {
                            let i = (next() % len.min(64)) as usize;
                            for k in 0..(next() % 12) as usize {
                                if let Some(x) = b.get_mut(i + k) {
                                    *x = 0xff;
                                }
                            }
                        }
                        4 => {
                            let i = (next() % len) as usize;
                            let ins: Vec<u8> = (0..(next() % 16)).map(|_| next() as u8).collect();
                            let at = i.min(b.len());
                            b.splice(at..at, ins);
                        }
                        _ => {
                            let i = (next() % len) as usize;
                            let j = (next() % len) as usize;
                            if i < b.len() && j < b.len() {
                                b.swap(i, j);
                            }
                        }
                    }
                }
                if let Ok(info) = validate(&b) {
                    accepted += 1;
                    assert!(b.len() <= MAX_RIV_BYTES && info.body_offset < b.len() && info.toc_keys <= MAX_TOC_KEYS);
                    assert!(info.first_artboard.as_ref().is_none_or(|s| s.len() <= MAX_LABEL_BYTES && !s.chars().any(char::is_control)));
                }
            }
        }
        // Mutations in the body keep the header valid, so many are accepted: the gate is the
        // header, not the object stream.
        assert!(accepted > 1000, "{accepted}");
    }
}
