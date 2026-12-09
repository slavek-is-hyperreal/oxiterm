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
    check_rt_import_with(field, sig, false)
}

fn is_user_bridge_scalar(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Bool
            | Ty::I8
            | Ty::I16
            | Ty::I32
            | Ty::I64
            | Ty::U8
            | Ty::U16
            | Ty::U32
            | Ty::U64
            | Ty::F32
            | Ty::F64
    )
}

fn is_user_bridge_param(ty: &Ty) -> bool {
    is_user_bridge_scalar(ty)
        || matches!(ty, Ty::Str)
        || matches!(ty, Ty::Array(elem) if **elem == Ty::U8)
}

/// Exact IR signature for a user-bridge `oxb_take_*` scalar helper, if `field` matches one.
pub fn user_bridge_take_sig(field: &str) -> Option<Sig> {
    let ret = match field {
        "oxb_take_i32" => Ty::I32,
        "oxb_take_i64" => Ty::I64,
        "oxb_take_f32" => Ty::F32,
        "oxb_take_f64" => Ty::F64,
        _ => return None,
    };
    Some(Sig {
        params: Vec::new(),
        rets: vec![ret],
    })
}

/// Whether `field` is a user-bridge export name (`oxb_u_<id>`) with an allowed boundary signature.
pub fn is_valid_user_bridge_export(field: &str, sig: &Sig) -> bool {
    let Some(rest) = field.strip_prefix("oxb_u_") else {
        return false;
    };
    !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && sig.params.iter().all(is_user_bridge_param)
        && sig.rets.len() <= 1
        && sig.rets.iter().all(is_user_bridge_scalar)
}

/// Why an `oxi:rt` import is not allowed (`None`: it is), optionally permitting custom 8.N
/// user-bridge exports (`oxb_u_*` and `oxb_take_{i32,i64,f32,f64}`) when the trusted toolchain
/// supplies a compiled local/inline Rust runtime.
pub fn check_rt_import_with(field: &str, sig: &Sig, allow_user_bridge: bool) -> Option<String> {
    if allow_user_bridge {
        if let Some(want) = user_bridge_take_sig(field) {
            return if want != *sig {
                Some(format!(
                    "`oxi:rt` import `{field}` has signature {}, expected {}",
                    crate::print::sig_text(sig),
                    crate::print::sig_text(&want)
                ))
            } else {
                None
            };
        }
        if field.starts_with("oxb_u_") {
            return if is_valid_user_bridge_export(field, sig) {
                None
            } else {
                Some(format!(
                    "`oxi:rt` user-bridge import `{field}` has invalid name or signature {}",
                    crate::print::sig_text(sig)
                ))
            };
        }
    }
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
