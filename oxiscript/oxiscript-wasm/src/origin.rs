//! IR origins of emitted code (stage 8.IR2 slice S6, spec 7.3): for every program function the code generator emits,
//! the ranges of its body (the instruction sequence after the locals declaration, `end` included) that belong to
//! each IR instruction or terminator, and glue (the structure the generator adds around them: `block`, `loop`, `end`,
//! branches to labels, the trailing `unreachable`). 8.Direct, the only consumer, builds its segment map from them (the
//! internal arms of one instruction, such as `array.push` fast and grow, are found by the meter from the bytes of the
//! instruction's range; 8.IR2 does not subdivide them). **Ranges are counted in Wasm operators, not bytes**: the linker
//! re-encodes the call, global and type indices of program bodies, so the byte length of a body grows by a few LEB bytes
//! while the operator sequence stays the same. Recorded for the v2 pipeline only (v1's peephole moves bytes),
//! valid for the linked module before metering (`instrument_fuel` rewrites the bodies).

/// What a range of bytes belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The `index`-th instruction of block `block` (block ids of the module given to `compile`, after capability erasure).
    Inst { block: u32, index: u32 },
    /// The terminator of block `block` (including the branch code it emits).
    Term { block: u32 },
    /// Structure the code generator adds between and around the instructions.
    Glue,
}

/// The origin map of one function: contiguous, non-empty ranges of operator numbers that tile `0..ops`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuncOrigins {
    pub name: String,
    /// Operators of the body after the locals declaration, the final `end` included.
    pub ops: u32,
    /// The same in bytes as emitted (before linking).
    pub code_len: u32,
    pub ranges: Vec<(u32, u32, Origin)>,
}

/// Turn the raw records (start, end, origin; in emission order; bytes may have been taken back by the placement, which
/// only ever shortens the tail of the code emitted so far) into a tiling of `0..code_len`.
pub(crate) fn tile(name: &str, raw: &[(usize, usize, Origin)], code: &[u8]) -> FuncOrigins {
    let code_len = code.len();
    // a later retraction can cut into an earlier record: an end never exceeds any later end, nor the code length
    let mut ends: Vec<usize> = raw.iter().map(|r| r.1.min(code_len)).collect();
    for i in (0..ends.len().saturating_sub(1)).rev() {
        ends[i] = ends[i].min(ends[i + 1]);
    }
    let mut ranges: Vec<(u32, u32, Origin)> = Vec::new();
    let mut at = 0usize;
    let mut push = |ranges: &mut Vec<(u32, u32, Origin)>, a: usize, b: usize, o: Origin| {
        if b > a {
            match ranges.last_mut() {
                Some(l) if l.2 == Origin::Glue && o == Origin::Glue => l.1 = b as u32,
                _ => ranges.push((a as u32, b as u32, o)),
            }
        }
    };
    for (r, end) in raw.iter().zip(&ends) {
        let start = r.0.clamp(at, *end);
        push(&mut ranges, at, start, Origin::Glue);
        push(&mut ranges, start, *end, r.2);
        at = at.max(*end);
    }
    push(&mut ranges, at, code_len, Origin::Glue);
    // byte offsets -> operator numbers (every boundary is the start of an operator)
    let mut op_at: std::collections::HashMap<usize, u32> = std::collections::HashMap::new();
    let mut n = 0u32;
    {
        let mut r = wasmparser::OperatorsReader::new(wasmparser::BinaryReader::new(code, 0));
        while !r.eof() {
            op_at.insert(r.original_position() as usize, n);
            if r.read().is_err() {
                break;
            }
            n += 1;
        }
    }
    op_at.insert(code_len, n);
    let conv: Vec<(u32, u32, Origin)> = ranges.iter().filter_map(|(a, b, o)| Some((*op_at.get(&(*a as usize))?, *op_at.get(&(*b as usize))?, *o))).filter(|(a, b, _)| b > a).collect();
    FuncOrigins { name: name.to_string(), ops: n, code_len: code_len as u32, ranges: conv }
}
