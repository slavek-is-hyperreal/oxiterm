//! `oxi test [paths] [--seed N] [--cases N] [--fuel N] [--json]`:
//! property-based test runner for OxiScript `law` declarations (stage 8.S4a).

use crate::check::{project_for, HostCache, EXIT_FATAL, EXIT_FINDINGS, EXIT_OK};
use crate::needs;
use crate::project::{self, Entry, ReadError};
use crate::report::{self, Diag, FixOut, SlashPath, ADVICE};
use crate::runcmd;
use oxiscript_abi::exports::HOST_PAYLOAD_MAX;
use oxiscript_abi::sanitize::sanitize_terminal;
use oxiscript_abi::target::Target;
use oxiscript_check::Discr;
use oxiscript_lower::{LawMeta, LawParam, LawTypeId, LawTypeNode, LawTypeTable};
use oxiscript_playground::run::DEFAULT_FUEL;
use oxiscript_runtime::{Error, Grants, Host, HostOptions, Limits, Runtime, Value};
use oxiscript_syntax::NumTy;
use serde_json::{json, Value as JsonValue};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub const DEFAULT_SEED: u64 = 20_261_204;
pub const DEFAULT_CASES: u32 = 100;
const MAX_SHRINK_EVALS: usize = 250;
const MAX_GEN_DEPTH: usize = 4;
/// Most value nodes one generated argument list may have. The encoded arguments must fit `HOST_PAYLOAD_MAX`
/// (4096 bytes) anyway, so a bigger input is discarded; the bound stops generation from building it first
/// (BAD ACTOR release 0.0.6, REL-02: `struct S{n} { a: S{n-1}; b: S{n-1}; }` doubled per level and hung `oxi test`).
const MAX_GEN_NODES: usize = 4096;

pub struct Args {
    pub paths: Vec<PathBuf>,
    pub seed: Option<u64>,
    pub cases: Option<u32>,
    pub fuel: Option<u64>,
    pub max_module_mib: Option<u32>,
    pub json: bool,
}

// ---------------------------------------------------------------------------
// Deterministic PRNG (SplitMix64 + FNV-1a)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn gen_range(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            return 0;
        }
        (self.next_u64() % (upper as u64)) as usize
    }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

pub fn derive_law_seed(base_seed: u64, file: &str, law_name: &str) -> u64 {
    splitmix64(base_seed ^ fnv1a(file) ^ fnv1a(law_name).rotate_left(17))
}

// ---------------------------------------------------------------------------
// Generated parameter values, binary encoding, formatting, shrinking
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum TestVal {
    Bool(bool),
    I8(i8),
    I16(i16),
    I32(i32),
    I64(i64),
    U8(u8),
    U16(u16),
    U32(u32),
    U64(u64),
    F32(f32),
    F64(f64),
    Str(String),
    Enum {
        type_name: String,
        repr: NumTy,
        variant_name: String,
        value: i128,
    },
    Null,
    Some(Box<TestVal>),
    Array(Vec<TestVal>),
    Struct {
        fields: Vec<(String, TestVal)>,
    },
    Union {
        discr_field: String,
        discr: Discr,
        variant_idx: usize,
        fields: Vec<(String, TestVal)>,
    },
}

impl TestVal {
    pub fn encode(&self, out: &mut Vec<u8>) {
        match self {
            TestVal::Bool(b) => out.push(u8::from(*b)),
            TestVal::I8(n) => out.push(*n as u8),
            TestVal::U8(n) => out.push(*n),
            TestVal::I16(n) => out.extend_from_slice(&n.to_le_bytes()),
            TestVal::U16(n) => out.extend_from_slice(&n.to_le_bytes()),
            TestVal::I32(n) => out.extend_from_slice(&n.to_le_bytes()),
            TestVal::U32(n) => out.extend_from_slice(&n.to_le_bytes()),
            TestVal::F32(n) => out.extend_from_slice(&n.to_bits().to_le_bytes()),
            TestVal::I64(n) => out.extend_from_slice(&n.to_le_bytes()),
            TestVal::U64(n) => out.extend_from_slice(&n.to_le_bytes()),
            TestVal::F64(n) => out.extend_from_slice(&n.to_bits().to_le_bytes()),
            TestVal::Str(s) => {
                let bytes = s.as_bytes();
                let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
                out.extend_from_slice(&len.to_le_bytes());
                out.extend_from_slice(bytes);
            }
            TestVal::Enum { repr, value, .. } => match repr {
                NumTy::I8 => out.push((*value as i8) as u8),
                NumTy::U8 => out.push(*value as u8),
                NumTy::I16 => out.extend_from_slice(&(*value as i16).to_le_bytes()),
                NumTy::U16 => out.extend_from_slice(&(*value as u16).to_le_bytes()),
                NumTy::I32 => out.extend_from_slice(&(*value as i32).to_le_bytes()),
                NumTy::U32 => out.extend_from_slice(&(*value as u32).to_le_bytes()),
                NumTy::I64 => out.extend_from_slice(&(*value as i64).to_le_bytes()),
                NumTy::U64 => out.extend_from_slice(&(*value as u64).to_le_bytes()),
                NumTy::F32 | NumTy::F64 => {}
            },
            TestVal::Null => out.push(0),
            TestVal::Some(v) => {
                out.push(1);
                v.encode(out);
            }
            TestVal::Array(xs) => {
                let len = u32::try_from(xs.len()).unwrap_or(u32::MAX);
                out.extend_from_slice(&len.to_le_bytes());
                for x in xs {
                    x.encode(out);
                }
            }
            TestVal::Struct { fields } => {
                for (_, v) in fields {
                    v.encode(out);
                }
            }
            TestVal::Union {
                variant_idx,
                fields,
                ..
            } => {
                let idx = u32::try_from(*variant_idx).unwrap_or(0);
                out.extend_from_slice(&idx.to_le_bytes());
                for (_, v) in fields {
                    v.encode(out);
                }
            }
        }
    }

    pub fn format_oxs(&self) -> String {
        match self {
            TestVal::Bool(b) => b.to_string(),
            TestVal::I8(n) => n.to_string(),
            TestVal::I16(n) => n.to_string(),
            TestVal::I32(n) => n.to_string(),
            TestVal::I64(n) => n.to_string(),
            TestVal::U8(n) => format!("{n}u8"),
            TestVal::U16(n) => format!("{n}u16"),
            TestVal::U32(n) => format!("{n}u32"),
            TestVal::U64(n) => format!("{n}u64"),
            TestVal::F32(n) => format_float_f64(f64::from(*n), true),
            TestVal::F64(n) => format_float_f64(*n, false),
            TestVal::Str(s) => format!("{s:?}"),
            TestVal::Enum {
                type_name,
                variant_name,
                ..
            } => format!("{type_name}.{variant_name}"),
            TestVal::Null => "null".to_string(),
            TestVal::Some(v) => v.format_oxs(),
            TestVal::Array(xs) => {
                let parts: Vec<String> = xs.iter().map(TestVal::format_oxs).collect();
                format!("[{}]", parts.join(", "))
            }
            TestVal::Struct { fields } => {
                if fields.is_empty() {
                    "{}".to_string()
                } else {
                    let parts: Vec<String> = fields
                        .iter()
                        .map(|(k, v)| format!("{k}: {}", v.format_oxs()))
                        .collect();
                    format!("{{ {} }}", parts.join(", "))
                }
            }
            TestVal::Union {
                discr_field,
                discr,
                fields,
                ..
            } => {
                let dstr = match discr {
                    Discr::Str(s) => format!("{s:?}"),
                    Discr::Int(n) => n.to_string(),
                    Discr::Bool(b) => b.to_string(),
                };
                let mut parts = vec![format!("{discr_field}: {dstr}")];
                for (k, v) in fields {
                    parts.push(format!("{k}: {}", v.format_oxs()));
                }
                format!("{{ {} }}", parts.join(", "))
            }
        }
    }
}

fn format_float_f64(x: f64, is_f32: bool) -> String {
    if x.is_nan() {
        return "NaN".to_string();
    }
    if x.is_infinite() {
        return if x.is_sign_positive() {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    if x == 0.0 {
        return if x.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    let s = if is_f32 {
        let f = x as f32;
        format!("{f:?}")
    } else {
        format!("{x:?}")
    };
    s.strip_suffix(".0").unwrap_or(&s).to_string()
}

pub fn encode_args(args: &[TestVal]) -> Vec<u8> {
    let mut buf = Vec::new();
    for a in args {
        a.encode(&mut buf);
    }
    buf
}

// ---------------------------------------------------------------------------
// Value generation
// ---------------------------------------------------------------------------

const I8_EDGES: &[i8] = &[0, -1, 1, i8::MIN, i8::MAX, i8::MIN + 1, i8::MAX - 1, 2, -2];
const I16_EDGES: &[i16] = &[0, -1, 1, i16::MIN, i16::MAX, i16::MIN + 1, i16::MAX - 1, 127, -128];
const I32_EDGES: &[i32] = &[
    0,
    -1,
    1,
    i32::MIN,
    i32::MAX,
    i32::MIN + 1,
    i32::MAX - 1,
    2,
    -2,
    1000,
    -1000,
];
const I64_EDGES: &[i64] = &[
    0,
    -1,
    1,
    i64::MIN,
    i64::MAX,
    i64::MIN + 1,
    i64::MAX - 1,
    i32::MIN as i64,
    i32::MAX as i64,
    1000,
    -1000,
];
const U8_EDGES: &[u8] = &[0, 1, u8::MAX, u8::MAX - 1, 2, 127, 128];
const U16_EDGES: &[u16] = &[0, 1, u16::MAX, u16::MAX - 1, 255, 256];
const U32_EDGES: &[u32] = &[0, 1, u32::MAX, u32::MAX - 1, 2, 1000];
const U64_EDGES: &[u64] = &[0, 1, u64::MAX, u64::MAX - 1, u32::MAX as u64, 2, 1000];

const F64_EDGES: &[f64] = &[
    0.0,
    -0.0,
    f64::NAN,
    f64::INFINITY,
    f64::NEG_INFINITY,
    // subnormals (denormals)
    f64::from_bits(1),
    f64::from_bits(0x8000_0000_0000_0001),
    f64::from_bits(0x000f_ffff_ffff_ffff),
    f64::MIN_POSITIVE,
    f64::MAX,
    f64::MIN,
    1.0,
    -1.0,
    0.5,
    -0.5,
    1e15,
    1e16,
    1e-5,
];

const F32_EDGES: &[f32] = &[
    0.0,
    -0.0,
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::from_bits(1),
    f32::from_bits(0x8000_0001),
    f32::from_bits(0x007f_ffff),
    f32::MIN_POSITIVE,
    f32::MAX,
    f32::MIN,
    1.0,
    -1.0,
    0.5,
    -0.5,
];

const STR_EDGES: &[&str] = &[
    "",
    " ",
    "\t\n\r",
    "0",
    "-1",
    "a",
    "NaN",
    "Infinity",
    "zażółć",
    "αβγ",
    "日本語",
    "€☃",
    "🦀🚀",
    "a🦀b",
    "true",
    "false",
];

fn gen_signed<T: Copy>(
    edges: &[T],
    from_i128: fn(i128) -> T,
    from_u64: fn(u64) -> T,
    case_idx: usize,
    exact_edge: bool,
    rng: &mut Rng,
) -> T {
    if exact_edge && case_idx < edges.len() {
        return edges[case_idx];
    }
    let roll = rng.gen_range(100);
    if case_idx < edges.len() && roll < 55 {
        let off = rng.gen_range(edges.len());
        return edges[(case_idx + off) % edges.len()];
    }
    if roll < 30 {
        edges[rng.gen_range(edges.len())]
    } else if roll < 68 {
        let v = i128::from(rng.next_u64() % 201) - 100;
        from_i128(v)
    } else if roll < 85 {
        let v = i128::from(rng.next_u64() % 200_001) - 100_000;
        from_i128(v)
    } else {
        from_u64(rng.next_u64())
    }
}

fn gen_unsigned<T: Copy>(
    edges: &[T],
    from_u64: fn(u64) -> T,
    case_idx: usize,
    exact_edge: bool,
    rng: &mut Rng,
) -> T {
    if exact_edge && case_idx < edges.len() {
        return edges[case_idx];
    }
    let roll = rng.gen_range(100);
    if case_idx < edges.len() && roll < 55 {
        let off = rng.gen_range(edges.len());
        return edges[(case_idx + off) % edges.len()];
    }
    if roll < 30 {
        edges[rng.gen_range(edges.len())]
    } else if roll < 68 {
        from_u64(rng.next_u64() % 101)
    } else if roll < 85 {
        from_u64(rng.next_u64() % 100_001)
    } else {
        from_u64(rng.next_u64())
    }
}

fn gen_f64(case_idx: usize, exact_edge: bool, rng: &mut Rng) -> f64 {
    if exact_edge && case_idx < F64_EDGES.len() {
        return F64_EDGES[case_idx];
    }
    let roll = rng.gen_range(100);
    if case_idx < F64_EDGES.len() && roll < 55 {
        let off = rng.gen_range(F64_EDGES.len());
        return F64_EDGES[(case_idx + off) % F64_EDGES.len()];
    }
    if roll < 35 {
        F64_EDGES[rng.gen_range(F64_EDGES.len())]
    } else if roll < 75 {
        // small finite float in [-100.0, 100.0]
        let mant = (rng.next_u64() % 2_000_001) as f64 - 1_000_000.0;
        mant / 10_000.0
    } else {
        // random bit pattern (may include denormals, large values, occasional NaN/Inf)
        let bits = rng.next_u64();
        f64::from_bits(bits)
    }
}

fn gen_f32(case_idx: usize, exact_edge: bool, rng: &mut Rng) -> f32 {
    if exact_edge && case_idx < F32_EDGES.len() {
        return F32_EDGES[case_idx];
    }
    let roll = rng.gen_range(100);
    if case_idx < F32_EDGES.len() && roll < 55 {
        let off = rng.gen_range(F32_EDGES.len());
        return F32_EDGES[(case_idx + off) % F32_EDGES.len()];
    }
    if roll < 35 {
        F32_EDGES[rng.gen_range(F32_EDGES.len())]
    } else if roll < 75 {
        let mant = (rng.next_u64() % 200_001) as f32 - 100_000.0;
        mant / 1000.0
    } else {
        f32::from_bits(rng.next_u64() as u32)
    }
}

fn gen_string(case_idx: usize, exact_edge: bool, rng: &mut Rng) -> String {
    if exact_edge && case_idx < STR_EDGES.len() {
        return STR_EDGES[case_idx].to_string();
    }
    let roll = rng.gen_range(100);
    if case_idx < STR_EDGES.len() && roll < 50 {
        let off = rng.gen_range(STR_EDGES.len());
        return STR_EDGES[(case_idx + off) % STR_EDGES.len()].to_string();
    }
    if roll < 30 {
        return STR_EDGES[rng.gen_range(STR_EDGES.len())].to_string();
    }
    let len = rng.gen_range(24);
    let mut s = String::new();
    for _ in 0..len {
        let bucket = rng.gen_range(100);
        let ch = if bucket < 65 {
            // Printable ASCII
            char::from_u32(0x20 + (rng.gen_range(95) as u32)).unwrap_or('a')
        } else if bucket < 80 {
            // 2-byte UTF-8 (Latin Extended / Greek)
            const TWO: &[char] = &['ą', 'ć', 'ę', 'ł', 'ń', 'ó', 'ś', 'ź', 'ż', 'é', 'ü', 'α', 'β', 'Ω'];
            TWO[rng.gen_range(TWO.len())]
        } else if bucket < 92 {
            // 3-byte UTF-8 (CJK / symbols)
            const THREE: &[char] = &['€', '☃', '★', '日', '本', '語', '中', '文'];
            THREE[rng.gen_range(THREE.len())]
        } else {
            // 4-byte UTF-8 (emoji / supplementary plane)
            const FOUR: &[char] = &['🦀', '🚀', '😀', '🔥', '𝄞', '𐍈'];
            FOUR[rng.gen_range(FOUR.len())]
        };
        s.push(ch);
    }
    s
}

/// The fewest value nodes a value of each law type can have (`usize::MAX` for a type with no finite value).
/// A fixpoint over the type table, so recursive unions get the size of their smallest variant.
#[must_use]
pub fn min_nodes(table: &LawTypeTable) -> Vec<usize> {
    let n = table.defs.len();
    let mut m = vec![usize::MAX; n];
    let sum = |m: &[usize], fields: &[(String, LawTypeId)]| {
        fields.iter().fold(1usize, |acc, (_, f)| acc.saturating_add(m[f.0]))
    };
    // every round fixes at least one more node, so `n + 1` rounds reach the fixpoint
    for _ in 0..=n {
        let mut changed = false;
        for (i, def) in table.defs.iter().enumerate() {
            let v = match def {
                LawTypeNode::Struct { fields, .. } => sum(&m, fields),
                LawTypeNode::Union { variants, .. } => {
                    variants.iter().map(|v| sum(&m, &v.fields)).min().unwrap_or(1)
                }
                _ => 1,
            };
            if v < m[i] {
                m[i] = v;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    m
}

/// Generation context: the type table, the minimum sizes of its types and the node budget left beyond
/// the minimum of everything still to be generated.
pub struct GenCtx<'t> {
    pub table: &'t LawTypeTable,
    pub mins: &'t [usize],
    pub slack: usize,
}

impl GenCtx<'_> {
    /// Spend `extra` nodes beyond the minimum, if the budget allows.
    fn take(&mut self, extra: usize) -> bool {
        if extra <= self.slack {
            self.slack -= extra;
            true
        } else {
            false
        }
    }
}

pub fn generate_val(
    cx: &mut GenCtx<'_>,
    id: LawTypeId,
    rng: &mut Rng,
    case_idx: usize,
    depth: usize,
    exact_edge: bool,
) -> TestVal {
    let ee = exact_edge && depth == 0;
    let table = cx.table;
    match &table.defs[id.0] {
        LawTypeNode::Bool => {
            if ee && case_idx < 2 {
                TestVal::Bool(case_idx == 1)
            } else {
                TestVal::Bool((rng.next_u64() & 1) == 1)
            }
        }
        LawTypeNode::I8 => TestVal::I8(gen_signed(I8_EDGES, |v| v as i8, |u| u as i8, case_idx, ee, rng)),
        LawTypeNode::I16 => TestVal::I16(gen_signed(I16_EDGES, |v| v as i16, |u| u as i16, case_idx, ee, rng)),
        LawTypeNode::I32 => TestVal::I32(gen_signed(I32_EDGES, |v| v as i32, |u| u as i32, case_idx, ee, rng)),
        LawTypeNode::I64 => TestVal::I64(gen_signed(I64_EDGES, |v| v as i64, u64::cast_signed, case_idx, ee, rng)),
        LawTypeNode::U8 => TestVal::U8(gen_unsigned(U8_EDGES, |u| u as u8, case_idx, ee, rng)),
        LawTypeNode::U16 => TestVal::U16(gen_unsigned(U16_EDGES, |u| u as u16, case_idx, ee, rng)),
        LawTypeNode::U32 => TestVal::U32(gen_unsigned(U32_EDGES, |u| u as u32, case_idx, ee, rng)),
        LawTypeNode::U64 => TestVal::U64(gen_unsigned(U64_EDGES, |u| u, case_idx, ee, rng)),
        LawTypeNode::F32 => TestVal::F32(gen_f32(case_idx, ee, rng)),
        LawTypeNode::F64 => TestVal::F64(gen_f64(case_idx, ee, rng)),
        LawTypeNode::Str => TestVal::Str(gen_string(case_idx, ee, rng)),
        LawTypeNode::Enum {
            name,
            repr,
            members,
        } => {
            if members.is_empty() {
                TestVal::Enum {
                    type_name: name.clone(),
                    repr: *repr,
                    variant_name: "0".to_string(),
                    value: 0,
                }
            } else {
                let idx = if ee && case_idx < members.len() {
                    case_idx
                } else if case_idx < members.len() {
                    (case_idx + rng.gen_range(members.len())) % members.len()
                } else {
                    rng.gen_range(members.len())
                };
                let (vname, val) = &members[idx];
                TestVal::Enum {
                    type_name: name.clone(),
                    repr: *repr,
                    variant_name: vname.clone(),
                    value: *val,
                }
            }
        }
        LawTypeNode::Nullable(inner) => {
            if depth >= MAX_GEN_DEPTH || (ee && case_idx == 0) || (!ee && rng.gen_range(100) < 25) || !cx.take(cx.mins[inner.0]) {
                TestVal::Null
            } else {
                TestVal::Some(Box::new(generate_val(cx, *inner, rng, case_idx, depth + 1, false)))
            }
        }
        LawTypeNode::Array(elem) => {
            if depth >= MAX_GEN_DEPTH {
                return TestVal::Array(Vec::new());
            }
            let max_len = if depth == 0 { 16 } else if depth == 1 { 6 } else { 3 };
            let roll = rng.gen_range(100);
            let len = if case_idx == 0 || roll < 20 {
                0
            } else if roll < 40 {
                1
            } else {
                1 + rng.gen_range(max_len)
            };
            let mut xs = Vec::with_capacity(len);
            for i in 0..len {
                if !cx.take(cx.mins[elem.0]) {
                    break;
                }
                xs.push(generate_val(cx, *elem, rng, case_idx.wrapping_add(i), depth + 1, false));
            }
            TestVal::Array(xs)
        }
        LawTypeNode::Struct { fields, .. } => {
            let mut out = Vec::with_capacity(fields.len());
            for (fname, fid) in fields {
                out.push((
                    fname.clone(),
                    generate_val(cx, *fid, rng, case_idx, depth + 1, false),
                ));
            }
            TestVal::Struct { fields: out }
        }
        LawTypeNode::Union {
            discr_field,
            variants,
            ..
        } => {
            if variants.is_empty() {
                return TestVal::Null;
            }
            let vi = if depth >= MAX_GEN_DEPTH {
                // Prefer the variant with the fewest fields so recursive unions terminate cleanly.
                variants
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, v)| v.fields.len())
                    .map_or(0, |(i, _)| i)
            } else if ee && case_idx < variants.len() {
                case_idx
            } else if case_idx < variants.len() && rng.gen_range(100) < 55 {
                (case_idx + rng.gen_range(variants.len())) % variants.len()
            } else {
                rng.gen_range(variants.len())
            };
            // a variant bigger than the smallest one spends budget; without enough, take the smallest
            let vsize = |v: &oxiscript_lower::LawVariant| v.fields.iter().fold(1usize, |a, (_, f)| a.saturating_add(cx.mins[f.0]));
            let smallest = variants.iter().enumerate().min_by_key(|(_, v)| vsize(v)).map_or(0, |(i, _)| i);
            let extra = vsize(&variants[vi]).saturating_sub(vsize(&variants[smallest]));
            let vi = if cx.take(extra) { vi } else { smallest };
            let v = &variants[vi];
            let mut out = Vec::with_capacity(v.fields.len());
            for (fname, fid) in &v.fields {
                out.push((
                    fname.clone(),
                    generate_val(cx, *fid, rng, case_idx, depth + 1, false),
                ));
            }
            TestVal::Union {
                discr_field: discr_field.clone(),
                discr: v.discr.clone(),
                variant_idx: vi,
                fields: out,
            }
        }
    }
}

/// The fewest value nodes the arguments of `params` can have together (saturating).
#[must_use]
pub fn min_args_nodes(mins: &[usize], params: &[LawParam]) -> usize {
    params.iter().fold(0usize, |a, p| a.saturating_add(mins[p.ty.0]))
}

/// Generate one argument list, or `None` when even the smallest one exceeds [`MAX_GEN_NODES`].
pub fn generate_args(
    table: &LawTypeTable,
    mins: &[usize],
    params: &[LawParam],
    rng: &mut Rng,
    case_idx: usize,
) -> Option<Vec<TestVal>> {
    let need = min_args_nodes(mins, params);
    if need > MAX_GEN_NODES {
        return None;
    }
    let mut cx = GenCtx { table, mins, slack: MAX_GEN_NODES - need };
    let mut args: Vec<TestVal> = params
        .iter()
        .enumerate()
        .map(|(pi, p)| generate_val(&mut cx, p.ty, rng, case_idx, 0, pi == 0))
        .collect();
    // Ensure encoded payload always fits ABI 1.0 scratch limit (HOST_PAYLOAD_MAX = 4096 bytes).
    while encode_args(&args).len() > HOST_PAYLOAD_MAX as usize {
        let mut shrank = false;
        for a in &mut args {
            if shrink_for_budget(a) {
                shrank = true;
                break;
            }
        }
        if !shrank {
            break;
        }
    }
    Some(args)
}

fn shrink_for_budget(v: &mut TestVal) -> bool {
    match v {
        TestVal::Array(xs) if !xs.is_empty() => {
            xs.truncate(xs.len() / 2);
            true
        }
        TestVal::Str(s) if s.len() > 8 => {
            let mut end = s.len() / 2;
            while end > 0 && !s.is_char_boundary(end) {
                end -= 1;
            }
            s.truncate(end);
            true
        }
        TestVal::Some(inner) => shrink_for_budget(inner),
        TestVal::Struct { fields } | TestVal::Union { fields, .. } => {
            for (_, fv) in fields {
                if shrink_for_budget(fv) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Shrinking
// ---------------------------------------------------------------------------

fn shrink_signed_i128(x: i128) -> Vec<i128> {
    if x == 0 {
        return Vec::new();
    }
    let mut out = vec![0];
    if x < 0 {
        if let Some(pos) = x.checked_neg() {
            out.push(pos);
        }
    }
    let half = x / 2;
    if half != 0 && half != x {
        out.push(half);
    }
    // approach `x` from below by halving the distance (x - x/4, x - x/8, ...): a boundary such as `x >= 990`
    // is then found in O(log x) evaluations instead of one decrement per evaluation
    let mut d = half / 2;
    while d != 0 {
        let cand = x - d;
        if cand != 0 && !out.contains(&cand) {
            out.push(cand);
        }
        d /= 2;
    }
    let step = if x > 0 { x - 1 } else { x + 1 };
    if step != 0 && !out.contains(&step) {
        out.push(step);
    }
    out
}

fn shrink_unsigned_u64(x: u64) -> Vec<u64> {
    if x == 0 {
        return Vec::new();
    }
    let mut out = vec![0];
    let half = x / 2;
    if half != 0 && half != x {
        out.push(half);
    }
    let mut d = half / 2;
    while d != 0 {
        let cand = x - d;
        if cand != 0 && !out.contains(&cand) {
            out.push(cand);
        }
        d /= 2;
    }
    let step = x - 1;
    if step != 0 && !out.contains(&step) {
        out.push(step);
    }
    out
}

fn shrink_float(x: f64) -> Vec<f64> {
    if x == 0.0 && x.is_sign_positive() {
        return Vec::new();
    }
    let mut out = vec![0.0];
    if x.is_nan() || x.is_infinite() {
        out.push(1.0);
        out.push(-1.0);
        return out;
    }
    if x < 0.0 {
        out.push(-x);
    }
    let t = x.trunc();
    if t.to_bits() != x.to_bits() && t.is_finite() {
        out.push(t);
    }
    let half = x / 2.0;
    if half.abs() >= 1e-9 && half.to_bits() != x.to_bits() {
        out.push(half);
    }
    if x.abs() >= 2.0 {
        let step = if x > 0.0 { x - 1.0 } else { x + 1.0 };
        if step.is_finite()
            && step.to_bits() != half.to_bits()
            && step.to_bits() != t.to_bits()
        {
            out.push(step);
        }
    }
    out
}

fn shrink_string(s: &str) -> Vec<String> {
    if s.is_empty() {
        return Vec::new();
    }
    let mut out = vec![String::new()];
    let chars: Vec<char> = s.chars().collect();
    if chars.len() > 1 {
        let mid = chars.len() / 2;
        out.push(chars[..mid].iter().collect());
        out.push(chars[mid..].iter().collect());
        if chars.len() <= 16 {
            for i in 0..chars.len() {
                let mut dropped = String::new();
                for (j, ch) in chars.iter().enumerate() {
                    if j != i {
                        dropped.push(*ch);
                    }
                }
                out.push(dropped);
            }
        }
    }
    for (i, &ch) in chars.iter().enumerate().take(8) {
        if ch != 'a' && !ch.is_ascii_digit() {
            let mut simp: Vec<char> = chars.clone();
            simp[i] = 'a';
            out.push(simp.into_iter().collect());
        }
    }
    out
}

pub fn shrink_candidates(v: &TestVal, table: &LawTypeTable, tid: LawTypeId) -> Vec<TestVal> {
    match (v, &table.defs[tid.0]) {
        (TestVal::Bool(true), _) => vec![TestVal::Bool(false)],
        (TestVal::Bool(false), _) => Vec::new(),
        (TestVal::I8(x), _) => shrink_signed_i128(i128::from(*x))
            .into_iter()
            .filter_map(|n| i8::try_from(n).ok().map(TestVal::I8))
            .collect(),
        (TestVal::I16(x), _) => shrink_signed_i128(i128::from(*x))
            .into_iter()
            .filter_map(|n| i16::try_from(n).ok().map(TestVal::I16))
            .collect(),
        (TestVal::I32(x), _) => shrink_signed_i128(i128::from(*x))
            .into_iter()
            .filter_map(|n| i32::try_from(n).ok().map(TestVal::I32))
            .collect(),
        (TestVal::I64(x), _) => shrink_signed_i128(i128::from(*x))
            .into_iter()
            .filter_map(|n| i64::try_from(n).ok().map(TestVal::I64))
            .collect(),
        (TestVal::U8(x), _) => shrink_unsigned_u64(u64::from(*x))
            .into_iter()
            .filter_map(|n| u8::try_from(n).ok().map(TestVal::U8))
            .collect(),
        (TestVal::U16(x), _) => shrink_unsigned_u64(u64::from(*x))
            .into_iter()
            .filter_map(|n| u16::try_from(n).ok().map(TestVal::U16))
            .collect(),
        (TestVal::U32(x), _) => shrink_unsigned_u64(u64::from(*x))
            .into_iter()
            .filter_map(|n| u32::try_from(n).ok().map(TestVal::U32))
            .collect(),
        (TestVal::U64(x), _) => shrink_unsigned_u64(*x)
            .into_iter()
            .map(TestVal::U64)
            .collect(),
        (TestVal::F32(x), _) => shrink_float(f64::from(*x))
            .into_iter()
            .map(|n| TestVal::F32(n as f32))
            .collect(),
        (TestVal::F64(x), _) => shrink_float(*x).into_iter().map(TestVal::F64).collect(),
        (TestVal::Str(s), _) => shrink_string(s).into_iter().map(TestVal::Str).collect(),
        (
            TestVal::Enum {
                type_name,
                repr,
                variant_name,
                ..
            },
            LawTypeNode::Enum { members, .. },
        ) => {
            let mut out = Vec::new();
            if let Some((first_name, first_val)) = members.first() {
                if first_name != variant_name {
                    out.push(TestVal::Enum {
                        type_name: type_name.clone(),
                        repr: *repr,
                        variant_name: first_name.clone(),
                        value: *first_val,
                    });
                }
            }
            out
        }
        (TestVal::Null, _) => Vec::new(),
        (TestVal::Some(inner), LawTypeNode::Nullable(inner_id)) => {
            let mut out = vec![TestVal::Null];
            for c in shrink_candidates(inner, table, *inner_id) {
                out.push(TestVal::Some(Box::new(c)));
            }
            out
        }
        (TestVal::Array(xs), LawTypeNode::Array(elem_id)) => {
            if xs.is_empty() {
                return Vec::new();
            }
            let mut out = vec![TestVal::Array(Vec::new())];
            if xs.len() > 1 {
                let mid = xs.len() / 2;
                out.push(TestVal::Array(xs[..mid].to_vec()));
                out.push(TestVal::Array(xs[mid..].to_vec()));
                for i in 0..xs.len() {
                    let mut removed = xs.clone();
                    removed.remove(i);
                    out.push(TestVal::Array(removed));
                }
            }
            for i in 0..xs.len() {
                for c in shrink_candidates(&xs[i], table, *elem_id) {
                    let mut edited = xs.clone();
                    edited[i] = c;
                    out.push(TestVal::Array(edited));
                }
            }
            out
        }
        (TestVal::Struct { fields }, LawTypeNode::Struct { fields: ftypes, .. }) => {
            let mut out = Vec::new();
            for (i, ((fname, fval), (_, fid))) in fields.iter().zip(ftypes.iter()).enumerate() {
                for c in shrink_candidates(fval, table, *fid) {
                    let mut next = fields.clone();
                    next[i] = (fname.clone(), c);
                    out.push(TestVal::Struct { fields: next });
                }
            }
            out
        }
        (
            TestVal::Union {
                discr_field,
                discr,
                variant_idx,
                fields,
            },
            LawTypeNode::Union { variants, .. },
        ) => {
            let mut out = Vec::new();
            if let Some(vdef) = variants.get(*variant_idx) {
                for (i, ((fname, fval), (_, fid))) in
                    fields.iter().zip(vdef.fields.iter()).enumerate()
                {
                    for c in shrink_candidates(fval, table, *fid) {
                        let mut next = fields.clone();
                        next[i] = (fname.clone(), c);
                        out.push(TestVal::Union {
                            discr_field: discr_field.clone(),
                            discr: discr.clone(),
                            variant_idx: *variant_idx,
                            fields: next,
                        });
                    }
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Execution and shrinking loop
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum EvalOutcome {
    Discard,
    Pass,
    Fail(FailKind),
}

#[derive(Clone, Debug)]
enum FailKind {
    False,
    Trap {
        reason: &'static str,
        code: String,
        detail: String,
    },
}

fn eval_case(rt: &mut Runtime, export: &str, args: &[TestVal]) -> EvalOutcome {
    let bytes = encode_args(args);
    if bytes.len() > HOST_PAYLOAD_MAX as usize {
        return EvalOutcome::Discard;
    }
    if rt.is_poisoned() && rt.restart().is_err() {
        return EvalOutcome::Fail(FailKind::Trap {
            reason: "engine",
            code: "OXS-E0426".to_string(),
            detail: "runtime failed to restart".to_string(),
        });
    }
    match rt.call_export(export, &[Value::Bytes(bytes)]) {
        Ok(vals) => match vals.first() {
            Some(Value::I32(0)) => EvalOutcome::Discard,
            Some(Value::I32(1)) => EvalOutcome::Pass,
            Some(Value::I32(2)) => EvalOutcome::Fail(FailKind::False),
            other => EvalOutcome::Fail(FailKind::Trap {
                reason: "engine",
                code: "OXS-I0001".to_string(),
                detail: format!("unexpected law return value: {other:?}"),
            }),
        },
        Err(e) => {
            let (reason, code, detail) = classify_runtime_err(&e);
            let _ = rt.restart();
            EvalOutcome::Fail(FailKind::Trap {
                reason,
                code,
                detail,
            })
        }
    }
}

fn classify_runtime_err(e: &Error) -> (&'static str, String, String) {
    let reason = match e {
        Error::Trap(t) => match (t.guest_kind, &t.cause) {
            (Some(k), _) => k.name(),
            (None, oxiscript_runtime::TrapCause::OutOfFuel) => "out_of_fuel",
            (None, oxiscript_runtime::TrapCause::StackOverflow) => "stack_overflow",
            (None, oxiscript_runtime::TrapCause::MemoryOutOfBounds) => "memory_bounds",
            (None, oxiscript_runtime::TrapCause::Unreachable) => "unreachable",
            (None, oxiscript_runtime::TrapCause::HostDenied { .. }) => "host_denied",
            (None, oxiscript_runtime::TrapCause::HostBadArgument(_)) => "host_bad_argument",
            (None, oxiscript_runtime::TrapCause::HostFailure(_) | oxiscript_runtime::TrapCause::QueueFull(_)) => "host_error",
            (None, oxiscript_runtime::TrapCause::Engine(_)) => "engine",
        },
        Error::Rejected(_) => "rejected",
        Error::Limit(_) => "limit",
        Error::Poisoned | Error::BadCall(_) => "engine",
    };
    (reason, e.code().to_string(), e.to_string())
}

fn same_failure(a: &FailKind, b: &FailKind) -> bool {
    match (a, b) {
        (FailKind::False, FailKind::False) => true,
        (FailKind::Trap { reason: x, .. }, FailKind::Trap { reason: y, .. }) => x == y,
        _ => false,
    }
}

fn shrink_failure(
    rt: &mut Runtime,
    export: &str,
    table: &LawTypeTable,
    params: &[LawParam],
    initial: Vec<TestVal>,
    initial_fail: FailKind,
) -> (Vec<TestVal>, FailKind, usize) {
    let mut best = initial;
    let mut best_fail = initial_fail;
    let mut evals = 0usize;
    let mut steps = 0usize;

    loop {
        let mut improved = false;
        'outer: for i in 0..params.len() {
            let candidates = shrink_candidates(&best[i], table, params[i].ty);
            for cand in candidates {
                if evals >= MAX_SHRINK_EVALS {
                    break 'outer;
                }
                let mut trial = best.clone();
                trial[i] = cand;
                if encode_args(&trial).len() > HOST_PAYLOAD_MAX as usize {
                    continue;
                }
                evals += 1;
                // a smaller input must fail the same way: `false` stays `false`, a trap keeps its reason
                if let EvalOutcome::Fail(kind) = eval_case(rt, export, &trial) {
                    if !same_failure(&best_fail, &kind) {
                        continue;
                    }
                    best = trial;
                    best_fail = kind;
                    steps += 1;
                    improved = true;
                    break 'outer;
                }
            }
        }
        if !improved || evals >= MAX_SHRINK_EVALS {
            break;
        }
    }

    (best, best_fail, steps)
}

// ---------------------------------------------------------------------------
// Reporting & CLI entry point
// ---------------------------------------------------------------------------

struct LawReport {
    name: String,
    file: String,
    status: &'static str,
    cases_run: u32,
    cases_discarded: u32,
    seed: u64,
    shrink_steps: usize,
    skip_reason: Option<String>,
    reproduce: Option<String>,
    counterexample: Option<JsonValue>,
}

fn fatal(json_out: bool, seed: u64, cases: u32, fuel: u64, msg: &str) -> i32 {
    let clean = sanitize_terminal(msg);
    if json_out {
        let doc = json!({
            "schema": report::SCHEMA_VERSION,
            "tool": "oxi",
            "version": env!("CARGO_PKG_VERSION"),
            "ok": false,
            "fatal": clean,
            "seed": seed,
            "cases": cases,
            "fuel": fuel,
            "files": [],
            "summary": {
                "laws": 0,
                "passed": 0,
                "failed": 0,
                "skipped": 0,
                "errors": 0,
                "warnings": 0,
            },
            "laws": [],
            "diagnostics": [],
        });
        println!("{}", serde_json::to_string_pretty(&doc).unwrap_or_default());
    } else {
        eprintln!("error: {clean}");
    }
    EXIT_FATAL
}

fn file_diag(path: &std::path::Path, e: &ReadError) -> Diag {
    let (code, why) = match e {
        ReadError::TooLarge(w) => ("OXS-E0012", w),
        ReadError::NotUtf8(w) | ReadError::Failed(w) | ReadError::Skipped(w) => ("OXS-E0014", w),
    };
    let p = report::Pos {
        byte: 0,
        line: 1,
        col: 1,
        utf16: 1,
    };
    Diag {
        code: code.to_string(),
        severity: report::severity_of(code),
        message: sanitize_terminal(&format!("cannot read the file: {why}")),
        file: path.strip_prefix("./").unwrap_or(path).slash(),
        range: report::Range {
            start: p.clone(),
            end: p,
        },
        fixes: Vec::new(),
    }
}

/// The flags that replay a run: the fuel limit changes which cases trap, so it is part of the reproduction.
fn repro_flags(seed: u64, cases: u32, fuel: u64) -> String {
    let mut s = format!("--seed {seed} --cases {cases}");
    if fuel != DEFAULT_FUEL {
        s.push_str(&format!(" --fuel {fuel}"));
    }
    s
}

/// A path as a shell word: quoted when it holds anything but plain path characters.
fn shell_word(p: &str) -> String {
    if !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "._-/+@:,".contains(c)) {
        p.to_string()
    } else {
        format!("'{}'", p.replace('\'', "'\\''"))
    }
}

fn run_one_law(
    rt: &mut Runtime,
    law: &LawMeta,
    types: &LawTypeTable,
    file_display: &str,
    base_seed: u64,
    target_cases: u32,
    fuel: u64,
) -> (LawReport, Option<(String, String)>) {
    let Some(export) = law.export_name.as_deref() else {
        return (
            LawReport {
                name: law.name.clone(),
                file: file_display.to_string(),
                status: "skipped",
                cases_run: 0,
                cases_discarded: 0,
                seed: base_seed,
                shrink_steps: 0,
                skip_reason: law.skip_reason.clone(),
                reproduce: None,
                counterexample: None,
            },
            None,
        );
    };

    let law_seed = derive_law_seed(base_seed, file_display, &law.name);
    let mut rng = Rng::new(law_seed);

    let effective_target = if law.params.is_empty() { 1 } else { target_cases };
    let max_attempts = effective_target.saturating_mul(20).max(200);
    let mut cases_run = 0u32;
    let mut cases_discarded = 0u32;
    let mut too_big = false;
    let mut found_fail: Option<(Vec<TestVal>, FailKind)> = None;

    let mins = min_nodes(types);
    for attempt in 0..max_attempts {
        let Some(args) = generate_args(types, &mins, &law.params, &mut rng, attempt as usize) else {
            // even the smallest input is too large to pass: every attempt would be discarded
            cases_discarded = max_attempts;
            too_big = true;
            break;
        };
        match eval_case(rt, export, &args) {
            EvalOutcome::Discard => {
                cases_discarded += 1;
            }
            EvalOutcome::Pass => {
                cases_run += 1;
                if cases_run >= effective_target {
                    break;
                }
            }
            EvalOutcome::Fail(kind) => {
                cases_run += 1;
                found_fail = Some((args, kind));
                break;
            }
        }
    }

    let Some((initial_args, initial_fail)) = found_fail else {
        if cases_run == 0 {
            return (
                LawReport {
                    name: law.name.clone(),
                    file: file_display.to_string(),
                    status: "skipped",
                    cases_run: 0,
                    cases_discarded,
                    seed: base_seed,
                    shrink_steps: 0,
                    skip_reason: Some(if too_big {
                        format!("the smallest input of this law has more than {MAX_GEN_NODES} value nodes (generator budget)")
                    } else {
                        "all generated inputs were rejected by `when` precondition".to_string()
                    }),
                    reproduce: None,
                    counterexample: None,
                },
                None,
            );
        }
        return (
            LawReport {
                name: law.name.clone(),
                file: file_display.to_string(),
                status: "passed",
                cases_run,
                cases_discarded,
                seed: base_seed,
                shrink_steps: 0,
                skip_reason: None,
                reproduce: None,
                counterexample: None,
            },
            None,
        );
    };

    let (shrunk_args, fail_kind, shrink_steps) =
        shrink_failure(rt, export, types, &law.params, initial_args, initial_fail);

    let arg_pairs: Vec<String> = law
        .params
        .iter()
        .zip(shrunk_args.iter())
        .map(|(p, v)| format!("{} = {}", p.name, v.format_oxs()))
        .collect();
    let args_str = if arg_pairs.is_empty() {
        "<no arguments>".to_string()
    } else {
        arg_pairs.join(", ")
    };

    let (reason_str, trap_json, trap_suffix) = match &fail_kind {
        FailKind::False => ("false", JsonValue::Null, String::new()),
        FailKind::Trap {
            reason,
            code,
            detail,
        } => {
            let desc = runcmd::explain(reason);
            (
                "trap",
                json!({
                    "reason": reason,
                    "code": code,
                    "detail": sanitize_terminal(detail),
                }),
                format!(" (trapped: {desc} [{code}])"),
            )
        }
    };

    let diag_msg = format!("law `{}` fails for {args_str}{trap_suffix}", law.name);
    let repro = format!(
        "oxi test {} {}",
        shell_word(&sanitize_terminal(file_display)),
        repro_flags(base_seed, target_cases, fuel)
    );
    let cx_args: Vec<JsonValue> = law
        .params
        .iter()
        .zip(shrunk_args.iter())
        .map(|(p, v)| {
            json!({
                "name": p.name,
                "type": p.ty_name,
                "value": v.format_oxs(),
            })
        })
        .collect();

    let report = LawReport {
        name: law.name.clone(),
        file: file_display.to_string(),
        status: "failed",
        cases_run,
        cases_discarded,
        seed: base_seed,
        shrink_steps,
        skip_reason: None,
        reproduce: Some(repro.clone()),
        counterexample: Some(json!({
            "args": cx_args,
            "reason": reason_str,
            "trap": trap_json,
        })),
    };
    (report, Some((diag_msg, repro)))
}

pub fn run(a: &Args) -> i32 {
    let base_seed = a.seed.unwrap_or(DEFAULT_SEED);
    let cases = a.cases.unwrap_or(DEFAULT_CASES);
    let fuel = a.fuel.unwrap_or(DEFAULT_FUEL);
    if cases == 0 {
        return fatal(a.json, base_seed, cases, fuel, "--cases must be at least 1");
    }
    if fuel == 0 {
        return fatal(a.json, base_seed, cases, fuel, "--fuel must be at least 1");
    }
    if a.max_module_mib == Some(0) {
        return fatal(a.json, base_seed, cases, fuel, "--max-module-mib must be at least 1 MiB");
    }

    let paths = if a.paths.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        a.paths.clone()
    };
    let mut files = Vec::new();
    for p in &paths {
        if !p.exists() {
            return fatal(
                a.json,
                base_seed,
                cases,
                fuel,
                &format!("{}: no such file or directory", p.display()),
            );
        }
        if let Err(e) = project::collect_oxs(p, &mut files) {
            return fatal(a.json, base_seed, cases, fuel, &e);
        }
    }

    let mut entries: Vec<(PathBuf, String)> = Vec::new();
    let mut diags: Vec<Diag> = Vec::new();
    let mut file_names: Vec<String> = Vec::new();
    for f in files {
        match project::read_regular(&f, project::MAX_SOURCE_BYTES) {
            Ok(s) => entries.push((f, s)),
            Err(ReadError::Skipped(why)) => {
                project::note(format!("{}: skipped ({why})", f.display()));
            }
            Err(ReadError::Failed(why)) => {
                return fatal(a.json, base_seed, cases, fuel, &format!("{}: {why}", f.display()));
            }
            Err(e @ (ReadError::TooLarge(_) | ReadError::NotUtf8(_))) => {
                file_names.push(f.strip_prefix("./").unwrap_or(&f).slash());
                diags.push(file_diag(&f, &e));
            }
        }
    }

    let mut cache: HostCache = HashMap::new();
    let mut seen: HashSet<(String, u32, u32, String)> = HashSet::new();
    let mut sources: HashMap<String, String> = HashMap::new();
    let mut rust_linked: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut law_reports: Vec<LawReport> = Vec::new();

    for (path, src) in &entries {
        let prj = match project_for(&mut cache, path) {
            Ok(h) => h,
            Err(e) => return fatal(a.json, base_seed, cases, fuel, &e),
        };
        let ent = Entry {
            path,
            src: src.clone(),
        };
        let check_run = project::check_entry(&ent, &prj.opts);
        let entry_display = check_run.files[0].display.clone();
        file_names.push(entry_display.clone());
        for f in &check_run.files {
            sources.entry(f.display.clone()).or_insert_with(|| f.src.clone());
        }
        rust_linked.extend(
            check_run
                .files
                .iter()
                .filter_map(|f| f.display.strip_prefix("rust:").map(str::to_string)),
        );

        let mut found = report::collect(&check_run);
        if let Some(m) = &prj.manifest {
            found.extend(needs::check(&check_run, m, &prj.opts.hosts));
            found.extend(crate::limits::check(&check_run, m));
        }
        let file_has_errors = found
            .iter()
            .any(|d| d.severity == "error" || d.severity == "internal");
        for d in found {
            if seen.insert((d.file.clone(), d.range.start.byte, d.range.end.byte, d.code.clone())) {
                diags.push(d);
            }
        }
        if file_has_errors {
            continue;
        }

        let compiled = match project::compile_laws_entry(&ent, &prj.opts, Target::Device, &crate::rust_bridge::effective_unsafe_allow(&prj.manifest.as_ref().map_or_default(|m| m.allow_unsafe_link.clone()))) {
            Ok(c) => c,
            Err(ds) => {
                for d in ds.0 {
                    let span = d
                        .span
                        .unwrap_or_else(|| oxiscript_syntax::Span::new(oxiscript_syntax::FileId(0), 0, 0));
                    if let Some(diag) = report::diag_at(&check_run.files, span, &d.code, d.message, Vec::new()) {
                        if seen.insert((
                            diag.file.clone(),
                            diag.range.start.byte,
                            diag.range.end.byte,
                            diag.code.clone(),
                        )) {
                            diags.push(diag);
                        }
                    }
                }
                continue;
            }
        };

        if compiled.laws.is_empty() {
            continue;
        }

        let mut rt_opt = if compiled.wasm.is_empty() {
            None
        } else {
            let limits = Limits {
                fuel_per_call: fuel,
                max_module_bytes: a.max_module_mib.map(|m| (m as usize).saturating_mul(1024 * 1024)),
                ..Limits::default()
            };
            let host = Host::with_options(
                limits,
                HostOptions {
                    no_clock: true,
                    max_target: Target::Device,
                    module_limit_hint: Some("host: oxi test (raise `--max-module-mib N` or omit it to disable)".into()),
                    ..HostOptions::default()
                },
            );
            match host.instantiate(&compiled.wasm, Grants::none()) {
                Ok(rt) => Some(rt),
                Err(e) => {
                    return fatal(
                        a.json,
                        base_seed,
                        cases,
                        fuel,
                        &format!("{entry_display}: failed to instantiate test module: {e}"),
                    );
                }
            }
        };

        for law in &compiled.laws {
            let (rep, fail_diag) = match rt_opt.as_mut() {
                Some(rt) => run_one_law(rt, law, &compiled.types, &entry_display, base_seed, cases, fuel),
                None => (
                    LawReport {
                        name: law.name.clone(),
                        file: entry_display.clone(),
                        status: "skipped",
                        cases_run: 0,
                        cases_discarded: 0,
                        seed: base_seed,
                        shrink_steps: 0,
                        skip_reason: law.skip_reason.clone(),
                        reproduce: None,
                        counterexample: None,
                    },
                    None,
                ),
            };
            if rep.status != "failed" && law.export_name.is_some() && !law.params.is_empty() && rep.cases_run < cases {
                let detail = if rep.cases_run == 0 {
                    format!(
                        "law `{}` was not tested: all {} generated inputs were discarded (a `when` precondition or an oversized input)",
                        law.name, rep.cases_discarded
                    )
                } else {
                    format!(
                        "law `{}` ran only {} of {cases} cases: {} generated inputs were discarded (a `when` precondition or an oversized input)",
                        law.name, rep.cases_run, rep.cases_discarded
                    )
                };
                if let Some(diag) = report::diag_at(&check_run.files, law.span, "OXS-L0003", detail, Vec::new()) {
                    diags.push(diag);
                }
            }
            if let Some((msg, repro)) = fail_diag {
                let advice = vec![FixOut {
                    title: format!("reproduce with `{repro}`"),
                    applicability: ADVICE,
                    edits: Vec::new(),
                }];
                if let Some(diag) = report::diag_at(&check_run.files, law.span, "OXS-L0001", msg, advice) {
                    diags.push(diag);
                }
            }
            if !a.json {
                let safe_file = sanitize_terminal(&rep.file);
                let safe_name = sanitize_terminal(&rep.name);
                match rep.status {
                    "passed" => {
                        if rep.cases_discarded > 0 {
                            println!(
                                "PASS {safe_file}: {safe_name} ({} cases, {} discarded)",
                                rep.cases_run, rep.cases_discarded
                            );
                        } else {
                            println!("PASS {safe_file}: {safe_name} ({} cases)", rep.cases_run);
                        }
                    }
                    "skipped" => {
                        let why = rep
                            .skip_reason
                            .as_deref()
                            .map_or_else(String::new, sanitize_terminal);
                        println!("SKIP {safe_file}: {safe_name} ({why})");
                    }
                    "failed" => {
                        println!(
                            "FAIL {safe_file}: {safe_name} (after {} case(s), {} shrink step(s))",
                            rep.cases_run, rep.shrink_steps
                        );
                    }
                    _ => {}
                }
            }
            law_reports.push(rep);
        }
    }

    for l in crate::rustnotice::lines(&rust_linked) {
        project::note(l);
    }

    diags.sort_by(|x, y| (&x.file, x.range.start.byte).cmp(&(&y.file, y.range.start.byte)));
    let errors = diags
        .iter()
        .filter(|d| d.severity == "error" || d.severity == "internal")
        .count();
    let warnings = diags.iter().filter(|d| d.severity == "warning").count();
    let passed = law_reports.iter().filter(|r| r.status == "passed").count();
    let failed = law_reports.iter().filter(|r| r.status == "failed").count();
    let skipped = law_reports.iter().filter(|r| r.status == "skipped").count();
    let ok = errors == 0 && failed == 0;
    let notes = project::notes();

    if a.json {
        let laws_json: Vec<JsonValue> = law_reports
            .iter()
            .map(|r| {
                let mut obj = json!({
                    "name": r.name,
                    "file": r.file,
                    "status": r.status,
                    "cases_run": r.cases_run,
                    "cases_discarded": r.cases_discarded,
                    "seed": r.seed,
                    "shrink_steps": r.shrink_steps,
                    "counterexample": r.counterexample,
                });
                if let Some(m) = obj.as_object_mut() {
                    if let Some(why) = &r.skip_reason {
                        m.insert("skip_reason".to_string(), json!(why));
                    }
                    if let Some(repro) = &r.reproduce {
                        m.insert("reproduce".to_string(), json!(repro));
                    }
                }
                obj
            })
            .collect();
        let mut doc = json!({
            "schema": report::SCHEMA_VERSION,
            "tool": "oxi",
            "version": env!("CARGO_PKG_VERSION"),
            "ok": ok,
            "fatal": JsonValue::Null,
            "seed": base_seed,
            "cases": cases,
            "fuel": fuel,
            "files": file_names,
            "summary": {
                "laws": law_reports.len(),
                "passed": passed,
                "failed": failed,
                "skipped": skipped,
                "errors": errors,
                "warnings": warnings,
            },
            "laws": laws_json,
            "diagnostics": diags.iter().map(report::diag_json).collect::<Vec<_>>(),
        });
        if !notes.is_empty() {
            if let Some(o) = doc.as_object_mut() {
                o.insert("notes".to_string(), json!(notes));
            }
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap_or_default());
    } else {
        let color = std::io::IsTerminal::is_terminal(&std::io::stderr());
        for d in &diags {
            eprintln!(
                "{}",
                report::render_human(d, &|f| sources.get(f).cloned(), color)
            );
        }
        for n in &notes {
            eprintln!("note: {}", sanitize_terminal(n));
        }
        if !ok {
            eprintln!("reproduce with: {}", repro_flags(base_seed, cases, fuel));
        }
        let outcome = if ok { "ok" } else { "FAILED" };
        println!(
            "test result: {outcome}. {passed} passed; {failed} failed; {skipped} skipped (seed {base_seed}, {cases} cases)"
        );
    }

    if ok {
        EXIT_OK
    } else {
        EXIT_FINDINGS
    }
}
