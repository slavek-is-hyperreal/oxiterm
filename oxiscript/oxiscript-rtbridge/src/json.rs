//! `serde_json` (MIT OR Apache-2.0): validate, pretty-print, JSON-pointer lookup (`rust:json`).

#[oxi_bindgen::module(name = "json")]
pub mod bindings {
    use alloc::format;
    use alloc::string::String;
    use serde_json::Value;

    fn parse(text: &str) -> Result<Value, String> {
        serde_json::from_str::<Value>(text).map_err(|e| format!("invalid JSON: {e}"))
    }

    /// `null` when `text` is one well-formed JSON value, else the parser's message.
    #[oxi::export(err_as_nullable)]
    pub fn validate(text: &str) -> Result<(), String> {
        parse(text).map(|_| ())
    }

    /// Two-space indented rendering; object keys come out sorted.
    #[oxi::export]
    pub fn pretty(text: &str) -> Result<String, String> {
        let v = parse(text)?;
        serde_json::to_string_pretty(&v).map_err(|e| format!("cannot print JSON: {e}"))
    }

    /// The compact JSON text of the value at the RFC 6901 `pointer` (`""` = whole document), `null` when it does not resolve.
    #[oxi::export]
    pub fn get(text: &str, pointer: &str) -> Result<Option<String>, String> {
        let v = parse(text)?;
        match v.pointer(pointer) {
            Some(x) => serde_json::to_string(x)
                .map(Some)
                .map_err(|e| format!("cannot print JSON: {e}")),
            None => Ok(None),
        }
    }
}

pub use bindings::*;
