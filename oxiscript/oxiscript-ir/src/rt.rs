//! The allow-list of `oxi:rt` imports a program may declare (8.N, the Rust bridge).
//!
//! `oxi:rt` is the linked runtime, resolved by the linker, not a host capability. A program
//! (IR text, or the lowering of a `rust:` shim) may import only the `oxb_*` bridge exports
//! below, with exactly these signatures. Every other runtime export (`oxi_free_bytes`,
//! `oxi_release`, ...) is reserved for the code generator's own imports and is a verifier
//! error in a program. The linker re-checks the same table against the blob's export types.

use crate::types::{Sig, Ty};

/// `(export name, parameter types, result type)` as seen at the IR level: `str` and `u8[]`
/// parameters flatten to `(ptr, len)` on the Wasm side, matching the blob's `u32` pairs.
pub const BRIDGE_IMPORTS: &[(&str, &[RtTy], RtTy)] = &[
    ("oxb_take", &[RtTy::Bytes], RtTy::I32),
    ("oxb_miniz_deflate", &[RtTy::Bytes, RtTy::I32], RtTy::I32),
    ("oxb_miniz_zlib_compress", &[RtTy::Bytes, RtTy::I32], RtTy::I32),
    ("oxb_miniz_inflate", &[RtTy::Bytes, RtTy::I32], RtTy::I32),
    ("oxb_miniz_zlib_decompress", &[RtTy::Bytes, RtTy::I32], RtTy::I32),
    ("oxb_regex_is_match", &[RtTy::Str, RtTy::Str], RtTy::I32),
    ("oxb_regex_find", &[RtTy::Str, RtTy::Str], RtTy::I32),
    ("oxb_regex_replace_all", &[RtTy::Str, RtTy::Str, RtTy::Str], RtTy::I32),
    ("oxb_json_validate", &[RtTy::Str], RtTy::I32),
    ("oxb_json_pretty", &[RtTy::Str], RtTy::I32),
    ("oxb_json_get", &[RtTy::Str, RtTy::Str], RtTy::I32),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtTy {
    I32,
    Str,
    Bytes,
}

impl RtTy {
    fn ty(self) -> Ty {
        match self {
            RtTy::I32 => Ty::I32,
            RtTy::Str => Ty::Str,
            RtTy::Bytes => Ty::Array(Box::new(Ty::U8)),
        }
    }
}

/// The bundled crate a bridge export belongs to (`oxb_regex_find` -> `regex`); `None` for the shared `oxb_take`
/// and for names that are not bridge exports.
pub fn bridge_crate(field: &str) -> Option<&str> {
    let rest = field.strip_prefix("oxb_")?;
    let (krate, _) = rest.split_once('_')?;
    BRIDGE_IMPORTS.iter().any(|(n, _, _)| *n == field).then_some(krate)
}

/// The exact IR signature of an allow-listed `oxi:rt` import, `None` for any other name.
pub fn bridge_sig(field: &str) -> Option<Sig> {
    BRIDGE_IMPORTS.iter().find(|(n, _, _)| *n == field).map(|(_, ps, r)| Sig {
        params: ps.iter().map(|p| p.ty()).collect(),
        rets: vec![r.ty()],
    })
}

/// Why an `oxi:rt` import is not allowed (`None`: it is).
pub fn check_rt_import(field: &str, sig: &Sig) -> Option<String> {
    match bridge_sig(field) {
        None => Some(format!(
            "`oxi:rt` import `{field}` is not an allow-listed bridge export (only the `oxb_*` exports of the linked Rust bridge may be imported)"
        )),
        Some(want) if want != *sig => Some(format!(
            "`oxi:rt` import `{field}` has signature {}, expected {}",
            crate::print::sig_text(sig),
            crate::print::sig_text(&want)
        )),
        Some(_) => None,
    }
}
