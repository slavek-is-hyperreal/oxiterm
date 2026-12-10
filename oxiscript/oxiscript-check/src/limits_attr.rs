//! `@limits(...)` on `main`: the resource request of a single-file program (stage 8.Lim, D-44, D-61).
//!
//! `@limits(fuel: 50000000, pump_fuel: 100000000, memory: 64, module: 4)`, `@limits(fuel: "unlimited")`.
//! The attribute is legal only on `export function main` of the entry module. The checker reports
//! a malformed request (`OXS-E0430`); the lowering and the CLI read the validated request with
//! [`request_of_module`], so one function decides what a request is.

use oxiscript_abi::limits::{LimitsRequest, RawValue};
use oxiscript_syntax::ast::{AttrValue, Attribute, ItemKind, LitKind, Module};
use oxiscript_syntax::Span;

/// Convert the arguments of one `@limits` attribute. The error carries the span of the offending
/// argument (or of the attribute) and the text for `OXS-E0430`.
pub fn request_of_attr(a: &Attribute, src: &str) -> Result<LimitsRequest, (Span, String)> {
    let mut r = LimitsRequest::default();
    if a.args.is_empty() {
        return Err((a.span, "`@limits` needs at least one key, for example `@limits(fuel: 50000000)`".into()));
    }
    for arg in &a.args {
        let Some(key) = &arg.key else {
            return Err((arg.span, "every `@limits` argument is `key: value` (keys: fuel, pump_fuel, memory, module)".into()));
        };
        let raw = match &arg.value {
            AttrValue::Lit(l) => match &l.kind {
                LitKind::Int { value, suffix: None } => {
                    // decimal digits only, as written (grammar.md section 4): no `0x`, `0b`, `_`, or leading zeros
                    let text = src.get(l.span.lo as usize..l.span.hi as usize).unwrap_or("");
                    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) || (text.len() > 1 && text.starts_with('0')) {
                        return Err((arg.span, format!("`{}` takes plain decimal digits (no `0x`, `0b`, `_` or leading zero), found `{}`", key.name, text.escape_default())));
                    }
                    RawValue::Int(u64::try_from(*value).ok())
                }
                LitKind::Int { suffix: Some(_), .. } => {
                    return Err((arg.span, format!("`{}` takes a plain integer without a type suffix", key.name)));
                }
                LitKind::Str(s) => RawValue::Str(s.clone()),
                LitKind::Bool(_) => RawValue::Other("a boolean"),
                LitKind::Float { .. } => RawValue::Other("a float"),
                LitKind::Null => RawValue::Other("null"),
            },
            AttrValue::Path(p) => {
                let text = p.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join(".");
                if key.name == "fuel" && text == "unlimited" {
                    return Err((arg.span, "write `fuel: \"unlimited\"` (a string)".into()));
                }
                return Err((arg.span, format!("`{}` takes an integer (or the string \"unlimited\" for `fuel`), found the name `{text}`", key.name)));
            }
        };
        r.set_attr(&key.name, &raw).map_err(|e| (arg.span, e))?;
    }
    r.validate().map_err(|e| (a.span, e))?;
    Ok(r)
}

/// The request of the entry module: the `@limits` attribute on `export function main`, if any.
/// Reads only that one place (never another function, never an imported module), so a request
/// cannot be smuggled in from elsewhere. The first malformed or duplicated attribute makes the
/// whole request `None`; the checker reports it.
pub fn request_of_module(m: &Module, src: &str) -> Option<LimitsRequest> {
    for it in &m.items {
        let ItemKind::Fn(f) = &it.kind else { continue };
        if f.name.name != "main" || !it.export {
            continue;
        }
        let mut found = it.attrs.iter().filter(|a| !a.inner && a.name.name == "limits");
        let first = found.next()?;
        if found.next().is_some() {
            return None;
        }
        return request_of_attr(first, src).ok().filter(|r| !r.is_empty());
    }
    None
}
