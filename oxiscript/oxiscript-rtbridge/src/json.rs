//! `serde_json` (MIT OR Apache-2.0): validate, pretty-print, JSON-pointer lookup.
//!
//! Objects are `BTreeMap`s (no `preserve_order`): keys print **sorted**, so the output is
//! deterministic and independent of insertion order. The parser's recursion limit (128)
//! turns hostile nesting into an `Err`.

use alloc::format;
use alloc::string::String;
use serde_json::Value;

fn parse(text: &str) -> Result<Value, String> {
    serde_json::from_str::<Value>(text).map_err(|e| format!("invalid JSON: {e}"))
}

/// `Ok(())` when `text` is one well-formed JSON value.
pub fn validate(text: &str) -> Result<(), String> {
    parse(text).map(|_| ())
}

/// Two-space indented rendering of the parsed value.
pub fn pretty(text: &str) -> Result<String, String> {
    let v = parse(text)?;
    serde_json::to_string_pretty(&v).map_err(|e| format!("cannot print JSON: {e}"))
}

/// The JSON text (compact) of the value at the RFC 6901 `pointer` (`""` = whole document),
/// `None` when the pointer does not resolve.
pub fn get(text: &str, pointer: &str) -> Result<Option<String>, String> {
    let v = parse(text)?;
    match v.pointer(pointer) {
        Some(x) => serde_json::to_string(x)
            .map(Some)
            .map_err(|e| format!("cannot print JSON: {e}")),
        None => Ok(None),
    }
}

#[cfg(target_arch = "wasm32")]
mod exports {
    use super::*;
    use crate::glue::{ret_opt_string, ret_scalar, ret_string, text};

    /// # Safety
    /// The range is a live string of the caller.
    #[no_mangle]
    pub unsafe extern "C" fn oxb_json_validate(t: u32, tl: u32) -> i32 {
        ret_scalar(validate(text(t, tl)).map(|()| 0))
    }
    /// # Safety
    /// As above.
    #[no_mangle]
    pub unsafe extern "C" fn oxb_json_pretty(t: u32, tl: u32) -> i32 {
        ret_string(pretty(text(t, tl)))
    }
    /// # Safety
    /// As above.
    #[no_mangle]
    pub unsafe extern "C" fn oxb_json_get(t: u32, tl: u32, p: u32, pl: u32) -> i32 {
        ret_opt_string(get(text(t, tl), text(p, pl)))
    }
}
