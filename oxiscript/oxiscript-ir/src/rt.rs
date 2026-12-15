//! The allow-list of `oxi:rt` imports a program may declare (8.N, the Rust bridge).
//!
//! `oxi:rt` is the linked runtime, resolved by the linker, not a host capability. A program
//! (IR text, or the lowering of a `rust:` shim) may import only the `oxb_*` bridge exports
//! listed in `rt_bridge_gen.rs` (generated directly from `oxi-bindgen` module metadata),
//! with exactly these signatures.

use crate::types::{Sig, Ty};

include!("rt_bridge_gen.rs");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RtTy {
    Void,
    Bool,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    Str,
    Bytes,
    Array(&'static RtTy),
    Fn(&'static [RtTy], &'static [RtTy]),
}

impl RtTy {
    fn ty(self) -> Ty {
        match self {
            RtTy::Void => Ty::I32,
            RtTy::Bool => Ty::Bool,
            RtTy::I8 => Ty::I8,
            RtTy::U8 => Ty::U8,
            RtTy::I16 => Ty::I16,
            RtTy::U16 => Ty::U16,
            RtTy::I32 => Ty::I32,
            RtTy::U32 => Ty::U32,
            RtTy::I64 => Ty::I64,
            RtTy::U64 => Ty::U64,
            RtTy::F32 => Ty::F32,
            RtTy::F64 => Ty::F64,
            RtTy::Str => Ty::Str,
            RtTy::Bytes => Ty::Array(Box::new(Ty::U8)),
            RtTy::Array(elem) => Ty::Array(Box::new(elem.ty())),
            RtTy::Fn(ps, rs) => Ty::Fn(Box::new(Sig {
                params: ps.iter().map(|p| p.ty()).collect(),
                rets: rs
                    .iter()
                    .filter(|r| **r != RtTy::Void)
                    .map(|r| r.ty())
                    .collect(),
            })),
        }
    }
}

/// Canonical crate names a bridge export belongs to (`oxb_regex_find` -> `&["regex"]`,
/// `oxb_miniz_deflate` -> `&["miniz", "miniz_oxide"]`); empty slice for `oxb_take`, `None` if unknown.
pub fn bridge_crates(field: &str) -> Option<&'static [&'static str]> {
    BRIDGE_IMPORTS
        .iter()
        .find(|(n, _, _, _)| *n == field)
        .map(|(_, ks, _, _)| *ks)
}

/// Primary bundled crate a bridge export belongs to (`oxb_regex_find` -> `regex`); `None` for
/// the shared `oxb_take` and for names that are not bridge exports.
pub fn bridge_crate(field: &str) -> Option<&'static str> {
    bridge_crates(field).and_then(|ks| ks.first().copied())
}

/// Exact IR signature of an allow-listed `oxi:rt` scheduler function (stage 8.4a step A1),
/// or `None` for any other name.
pub fn sched_import_sig(field: &str) -> Option<Sig> {
    let poll_fn = Ty::Fn(Box::new(Sig {
        params: vec![],
        rets: vec![Ty::I32],
    }));
    let cancel_fn = Ty::Fn(Box::new(Sig {
        params: vec![],
        rets: vec![],
    }));
    Some(match field {
        "oxi_sched_spawn" => Sig {
            params: vec![poll_fn, cancel_fn],
            rets: vec![Ty::U64],
        },
        "oxi_sched_wake" | "oxi_sched_cancel" => Sig {
            params: vec![Ty::U32, Ty::U32],
            rets: vec![],
        },
        "oxi_sched_cur_id"
        | "oxi_sched_cur_gen"
        | "oxi_sched_live_tasks"
        | "oxi_sched_ready_count"
        | "oxi_sched_drain" => Sig {
            params: vec![],
            rets: vec![Ty::U32],
        },
        _ => return None,
    })
}

/// True if `field` is an allow-listed guest scheduler import in `oxi:rt`.
pub fn is_sched_import(field: &str) -> bool {
    sched_import_sig(field).is_some()
}

/// The exact IR signature of an allow-listed `oxi:rt` import, `None` for any other name.
pub fn bridge_sig(field: &str) -> Option<Sig> {
    BRIDGE_IMPORTS.iter().find(|(n, _, _, _)| *n == field).map(|(_, _, ps, r)| Sig {
        params: ps.iter().map(|p| p.ty()).collect(),
        rets: if *r == RtTy::Void { Vec::new() } else { vec![r.ty()] },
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
            return if want == *sig {
                None
            } else {
                Some(format!(
                    "`oxi:rt` import `{field}` has signature {}, expected {}",
                    crate::print::sig_text(sig),
                    crate::print::sig_text(&want)
                ))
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
    if let Some(want) = sched_import_sig(field) {
        return if want == *sig {
            None
        } else {
            Some(format!(
                "`oxi:rt` import `{field}` has signature {}, expected {}",
                crate::print::sig_text(sig),
                crate::print::sig_text(&want)
            ))
        };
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
