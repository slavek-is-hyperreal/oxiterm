//! `serde_json` + `serde` derive (MIT OR Apache-2.0): full `JsonValue` DOM, stringify/minify, and typed `serde` structs (`rust:serde_json`).

#[oxi_bindgen::module(name = "serde_json")]
pub mod bindings {
    use alloc::format;
    use alloc::string::{String, ToString};
    use alloc::vec::Vec;
    use serde::{Deserialize, Serialize};
    use serde_json::Value;

    /// Typed configuration struct demonstrating `serde::Deserialize` / `serde::Serialize` derive.
    #[oxi::export(eq)]
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct ServiceConfig {
        pub host: String,
        pub port: u16,
        pub tls: bool,
        pub tags: Vec<String>,
    }

    /// Kind tag of a [`JsonValue`].
    #[oxi::export]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[repr(i32)]
    pub enum JsonKind {
        Null = 0,
        Bool = 1,
        Number = 2,
        String = 3,
        Array = 4,
        Object = 5,
    }

    /// Parsed JSON DOM handle (`BTreeMap` objects: keys iterate & serialize in deterministic sorted order).
    /// Call `.deinit()` when finished.
    #[oxi::export(class)]
    pub struct JsonValue {
        val: Value,
    }

    #[oxi::export]
    impl JsonValue {
        /// Parse UTF-8 JSON text into a `JsonValue` handle.
        #[oxi::export]
        pub fn parse(text: &str) -> Result<Self, String> {
            let val: Value = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
            Ok(Self { val })
        }

        /// Compact JSON serialization (sorted object keys).
        #[oxi::export]
        pub fn stringify(&self) -> Result<String, String> {
            serde_json::to_string(&self.val).map_err(|e| format!("stringify error: {e}"))
        }

        /// Two-space indented JSON serialization (sorted object keys).
        #[oxi::export]
        pub fn stringify_pretty(&self) -> Result<String, String> {
            serde_json::to_string_pretty(&self.val).map_err(|e| format!("stringify error: {e}"))
        }

        /// Inspect the dynamic type of this JSON value.
        #[oxi::export]
        pub fn kind(&self) -> JsonKind {
            match &self.val {
                Value::Null => JsonKind::Null,
                Value::Bool(_) => JsonKind::Bool,
                Value::Number(_) => JsonKind::Number,
                Value::String(_) => JsonKind::String,
                Value::Array(_) => JsonKind::Array,
                Value::Object(_) => JsonKind::Object,
            }
        }

        #[oxi::export]
        pub fn as_bool(&self) -> Option<bool> {
            self.val.as_bool()
        }

        #[oxi::export]
        pub fn as_i64(&self) -> Option<i64> {
            self.val.as_i64()
        }

        #[oxi::export]
        pub fn as_f64(&self) -> Option<f64> {
            self.val.as_f64()
        }

        #[oxi::export]
        pub fn as_str_val(&self) -> Option<String> {
            self.val.as_str().map(ToString::to_string)
        }

        /// Length of an array or object (`0` for scalars).
        #[allow(clippy::len_without_is_empty)]
        #[oxi::export]
        pub fn len(&self) -> i32 {
            match &self.val {
                Value::Array(a) => a.len() as i32,
                Value::Object(m) => m.len() as i32,
                _ => 0,
            }
        }

        /// Clone the child at `key` of an object into a new `JsonValue` handle, or `null`.
        #[oxi::export]
        pub fn get_key(&self, key: &str) -> Option<Self> {
            self.val.get(key).cloned().map(|val| Self { val })
        }

        /// Clone the child at `index` of an array into a new `JsonValue` handle, or `null`.
        #[oxi::export]
        pub fn get_index(&self, index: i32) -> Option<Self> {
            usize::try_from(index)
                .ok()
                .and_then(|i| self.val.get(i))
                .cloned()
                .map(|val| Self { val })
        }

        /// Sorted object keys (`[]` for non-objects).
        #[oxi::export]
        pub fn keys(&self) -> Vec<String> {
            match &self.val {
                Value::Object(m) => m.keys().cloned().collect(),
                _ => Vec::new(),
            }
        }

        /// Compact JSON of the node targeted by RFC 6901 `pointer`.
        #[oxi::export]
        pub fn pointer(&self, ptr: &str) -> Result<Option<String>, String> {
            match self.val.pointer(ptr) {
                Some(x) => serde_json::to_string(x)
                    .map(Some)
                    .map_err(|e| format!("stringify error: {e}")),
                None => Ok(None),
            }
        }
    }

    /// Return `true` when `text` is valid JSON, else parser error.
    #[oxi::export]
    pub fn is_valid(text: &str) -> Result<bool, String> {
        let _: Value = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
        Ok(true)
    }

    /// Canonical compact serialization of `text`.
    #[oxi::export]
    pub fn minify(text: &str) -> Result<String, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
        serde_json::to_string(&v).map_err(|e| format!("stringify error: {e}"))
    }

    /// Pretty-print `text` with sorted object keys.
    #[oxi::export]
    pub fn pretty(text: &str) -> Result<String, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
        serde_json::to_string_pretty(&v).map_err(|e| format!("stringify error: {e}"))
    }

    /// Deserialize a `ServiceConfig` via derived `serde::Deserialize`.
    #[oxi::export]
    pub fn parse_config(text: &str) -> Result<ServiceConfig, String> {
        serde_json::from_str(text).map_err(|e| format!("config decode error: {e}"))
    }

    /// Serialize a `ServiceConfig` via derived `serde::Serialize`.
    #[allow(clippy::needless_pass_by_value)]
    #[oxi::export]
    pub fn format_config(cfg: ServiceConfig) -> Result<String, String> {
        serde_json::to_string(&cfg).map_err(|e| format!("config encode error: {e}"))
    }
}

pub use bindings::*;
