//! Resource requests (stage 8.Lim, owner decision D-44).
//!
//! A program may *ask* for the resources it needs: fuel per call, the aggregate fuel of one pump
//! and linear memory. It asks in `oxi.toml` (`[limits]`) or, for a single file, with an attribute
//! on `main` (`@limits(fuel: 50000000, memory: 64)`). `oxi build` writes the request into the
//! `oxi.manifest` section as one `limits` line; the host loader compares it with its own policy
//! before instantiation. A request is never a command: it can only be granted (up to the host
//! maximum), refused, or granted less, and without a request nothing changes.
//!
//! Keys (the same in the attribute, in `oxi.toml` and in the manifest line):
//!
//! | key | value | unit |
//! |---|---|---|
//! | `fuel` | integer `1..=MAX_REQUEST_FUEL`, or `"unlimited"` (a request only) | instructions per guest call |
//! | `pump_fuel` | integer `1..=MAX_REQUEST_FUEL` | instructions per `pump` |
//! | `memory` | integer `1..=MAX_REQUEST_MEMORY_MIB` | MiB of linear memory (16 pages of 64 KiB) |
//! | `module` / `module_mib` | integer `1..=MAX_REQUEST_MODULE_MIB` (`module` in `@limits`, `module_mib` in `oxi.toml`) | MiB of `.wasm` output (build-time warning budget only) |
//!
//! Manifest line: `limits fuel=50000000 pump_fuel=100000000 memory=64` (keys in this order, each
//! at most once, canonical decimals; `fuel=unlimited` is the only non-numeric value and cannot be
//! combined with `pump_fuel`, because an unlimited fuel leaves nothing to cap).

use std::fmt::{self, Write};

/// Largest finite fuel a program may ask for (2^50 instructions: far beyond any run, and far
/// below `u64::MAX`, so sums of requests cannot overflow).
pub const MAX_REQUEST_FUEL: u64 = 1 << 50;
/// Largest memory a program may ask for (MiB). A Wasm32 memory is at most 4 GiB (65 536 pages).
pub const MAX_REQUEST_MEMORY_MIB: u32 = 4095;
/// Largest module size budget a programmer may declare (MiB).
pub const MAX_REQUEST_MODULE_MIB: u32 = 4095;
/// The runtime request keys, in the order the manifest line prints them.
pub const KEYS: [&str; 3] = ["fuel", "pump_fuel", "memory"];
/// The `@limits(...)` attribute keys.
pub const ATTR_KEYS: [&str; 4] = ["fuel", "pump_fuel", "memory", "module"];
/// The `oxi.toml` `[limits]` keys.
pub const TOML_KEYS: [&str; 4] = ["fuel", "pump_fuel", "memory", "module_mib"];
/// 64 KiB Wasm pages per MiB.
pub const PAGES_PER_MIB: u32 = 16;

/// What a program asks for fuel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FuelRequest {
    Finite(u64),
    /// No instruction budget (the wall-clock and memory limits stay). A request only: the host
    /// must allow it explicitly.
    Unlimited,
}

impl fmt::Display for FuelRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FuelRequest::Finite(n) => write!(f, "{n}"),
            FuelRequest::Unlimited => f.write_str("unlimited"),
        }
    }
}

/// A resource request. Every field is optional; an empty request is no request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LimitsRequest {
    pub fuel: Option<FuelRequest>,
    pub pump_fuel: Option<u64>,
    /// MiB of linear memory.
    pub memory_mib: Option<u32>,
    /// Programmer's build-time `.wasm` size budget in MiB (`@limits(module: N)` or `[limits] module_mib = N`).
    /// Never written to `oxi.manifest` and never blocks execution (D-61).
    pub module_mib: Option<u32>,
}

/// One raw value of a key as the front ends see it (attribute literal, TOML value, manifest token).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RawValue {
    /// A non-negative integer. `None` when it does not fit `u64`.
    Int(Option<u64>),
    /// A negative integer.
    Negative,
    Str(String),
    /// A float, boolean, array, ...: what it is, for the message.
    Other(&'static str),
}

impl LimitsRequest {
    pub fn is_empty(&self) -> bool {
        self.fuel.is_none()
            && self.pump_fuel.is_none()
            && self.memory_mib.is_none()
            && self.module_mib.is_none()
    }

    fn set_inner(&mut self, key: &str, v: &RawValue, module_key: Option<&str>, known: &[&str]) -> Result<(), String> {
        let dup = |k: &str| format!("`{k}` is given twice");
        let num = |k: &str, v: &RawValue, max: u64| -> Result<u64, String> {
            match v {
                RawValue::Int(Some(n)) if (1..=max).contains(n) => Ok(*n),
                RawValue::Int(Some(0)) => Err(format!("`{k}` must be at least 1")),
                RawValue::Int(Some(n)) => Err(format!("`{k}` = {n} is above the largest request ({max})")),
                RawValue::Int(None) => Err(format!("`{k}` does not fit a 64-bit integer (the largest request is {max})")),
                RawValue::Negative => Err(format!("`{k}` must not be negative")),
                RawValue::Str(s) => Err(format!("`{k}` must be an integer, found the string \"{}\"", s.escape_default())),
                RawValue::Other(what) => Err(format!("`{k}` must be an integer, found {what}")),
            }
        };
        if module_key.is_some_and(|mk| mk == key) {
            if self.module_mib.is_some() {
                return Err(dup(key));
            }
            self.module_mib = Some(num(key, v, u64::from(MAX_REQUEST_MODULE_MIB))? as u32);
            return Ok(());
        }
        match key {
            "fuel" => {
                if self.fuel.is_some() {
                    return Err(dup(key));
                }
                self.fuel = Some(match v {
                    RawValue::Str(s) if s == "unlimited" => FuelRequest::Unlimited,
                    RawValue::Str(s) => {
                        return Err(format!("`fuel` takes an integer or \"unlimited\", found the string \"{}\"", s.escape_default()))
                    }
                    other => FuelRequest::Finite(num(key, other, MAX_REQUEST_FUEL)?),
                });
            }
            "pump_fuel" => {
                if self.pump_fuel.is_some() {
                    return Err(dup(key));
                }
                self.pump_fuel = Some(num(key, v, MAX_REQUEST_FUEL)?);
            }
            "memory" => {
                if self.memory_mib.is_some() {
                    return Err(dup(key));
                }
                self.memory_mib = Some(num(key, v, u64::from(MAX_REQUEST_MEMORY_MIB))? as u32);
            }
            other => return Err(format!("unknown key `{}` (known: {})", other.escape_default(), known.join(", "))),
        }
        Ok(())
    }

    /// Set one manifest-line key (`fuel`, `pump_fuel`, `memory`).
    pub fn set(&mut self, key: &str, v: &RawValue) -> Result<(), String> {
        self.set_inner(key, v, None, &KEYS)
    }

    /// Set one `@limits(...)` attribute key (`fuel`, `pump_fuel`, `memory`, `module`).
    pub fn set_attr(&mut self, key: &str, v: &RawValue) -> Result<(), String> {
        self.set_inner(key, v, Some("module"), &ATTR_KEYS)
    }

    /// Set one `oxi.toml` `[limits]` key (`fuel`, `pump_fuel`, `memory`, `module_mib`).
    pub fn set_manifest_key(&mut self, key: &str, v: &RawValue) -> Result<(), String> {
        self.set_inner(key, v, Some("module_mib"), &TOML_KEYS)
    }

    /// Rules between keys; call after every key was set.
    pub fn validate(&self) -> Result<(), String> {
        if self.fuel == Some(FuelRequest::Unlimited) && self.pump_fuel.is_some() {
            return Err("`pump_fuel` cannot be combined with `fuel: unlimited` (an unlimited fuel leaves nothing to cap)".into());
        }
        Ok(())
    }

    /// The `limits` manifest line (without the newline), `None` when there is no runtime request.
    /// `module_mib` is a build-time budget only and is never written to `oxi.manifest`.
    pub fn manifest_line(&self) -> Option<String> {
        if self.fuel.is_none() && self.pump_fuel.is_none() && self.memory_mib.is_none() {
            return None;
        }
        let mut s = String::from("limits");
        if let Some(f) = self.fuel {
            let _ = write!(s, " fuel={f}");
        }
        if let Some(p) = self.pump_fuel {
            let _ = write!(s, " pump_fuel={p}");
        }
        if let Some(m) = self.memory_mib {
            let _ = write!(s, " memory={m}");
        }
        Some(s)
    }

    /// Parse the tokens after `limits` in a manifest line (`fuel=5 memory=2`). Strict: canonical
    /// decimals, keys in print order, no duplicates, at least one key.
    pub fn parse_tokens(tokens: &[&str]) -> Result<LimitsRequest, String> {
        if tokens.is_empty() {
            return Err("`limits` needs at least one key".into());
        }
        let mut r = LimitsRequest::default();
        let mut last = None;
        for t in tokens {
            let (k, v) = t.split_once('=').ok_or_else(|| format!("bad limits token `{}` (expected key=value)", t.escape_default()))?;
            let pos = KEYS.iter().position(|x| *x == k).ok_or_else(|| format!("unknown limits key `{}`", k.escape_default()))?;
            if last.is_some_and(|l| pos <= l) {
                return Err(format!("limits key `{k}` is repeated or out of order (order: {})", KEYS.join(", ")));
            }
            last = Some(pos);
            let raw = if v == "unlimited" {
                RawValue::Str(v.to_string())
            } else if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) && !(v.len() > 1 && v.starts_with('0')) {
                RawValue::Int(v.parse().ok())
            } else {
                return Err(format!("bad limits value `{}` for `{k}` (canonical decimal or `unlimited`)", v.escape_default()));
            };
            r.set(k, &raw)?;
        }
        r.validate()?;
        Ok(r)
    }
}

impl fmt::Display for LimitsRequest {
    /// `fuel unlimited, memory 64 MiB` (for messages and reports).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts: Vec<String> = Vec::new();
        if let Some(x) = self.fuel {
            parts.push(format!("fuel {x}"));
        }
        if let Some(x) = self.pump_fuel {
            parts.push(format!("pump_fuel {x}"));
        }
        if let Some(x) = self.memory_mib {
            parts.push(format!("memory {x} MiB"));
        }
        if let Some(x) = self.module_mib {
            parts.push(format!("module {x} MiB"));
        }
        f.write_str(&parts.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_round_trip() {
        let r = LimitsRequest { fuel: Some(FuelRequest::Finite(5)), pump_fuel: Some(9), memory_mib: Some(2), module_mib: None };
        let l = r.manifest_line().unwrap();
        assert_eq!(l, "limits fuel=5 pump_fuel=9 memory=2");
        let toks: Vec<&str> = l.split(' ').skip(1).collect();
        assert_eq!(LimitsRequest::parse_tokens(&toks).unwrap(), r);
        assert!(LimitsRequest::default().manifest_line().is_none());
        let budget_only = LimitsRequest { module_mib: Some(4), ..Default::default() };
        assert!(!budget_only.is_empty());
        assert!(budget_only.manifest_line().is_none());
    }

    #[test]
    fn module_budget_keys_for_attr_and_toml() {
        let mut a = LimitsRequest::default();
        assert!(a.set_attr("module", &RawValue::Int(Some(8))).is_ok());
        assert_eq!(a.module_mib, Some(8));
        assert!(a.set_attr("module_mib", &RawValue::Int(Some(8))).is_err());

        let mut t = LimitsRequest::default();
        assert!(t.set_manifest_key("module_mib", &RawValue::Int(Some(8))).is_ok());
        assert_eq!(t.module_mib, Some(8));
        assert!(t.set_manifest_key("module", &RawValue::Int(Some(8))).is_err());
        assert!(t.set_manifest_key("module_mib", &RawValue::Int(Some(0))).is_err());
        assert!(t.set_manifest_key("module_mib", &RawValue::Int(Some(4096))).is_err());
        assert!(t.set_manifest_key("module_mib", &RawValue::Str("unlimited".into())).is_err());
    }

    #[test]
    fn strict_tokens() {
        for bad in [
            vec!["fuel=0"],
            vec!["fuel=01"],
            vec!["fuel=+1"],
            vec!["fuel=-1"],
            vec!["fuel=99999999999999999999"],
            vec!["fuel=1125899906842625"],
            vec!["memory=unlimited"],
            vec!["memory=4096"],
            vec!["memory=0"],
            vec!["pump_fuel=unlimited"],
            vec!["fuel=unlimited", "pump_fuel=5"],
            vec!["memory=1", "fuel=1"],
            vec!["fuel=1", "fuel=2"],
            vec!["fuel"],
            vec!["fuel="],
            vec!["Fuel=1"],
            vec!["bogus=1"],
            vec![],
        ] {
            assert!(LimitsRequest::parse_tokens(&bad).is_err(), "{bad:?}");
        }
        assert!(LimitsRequest::parse_tokens(&["fuel=unlimited"]).is_ok());
        assert!(LimitsRequest::parse_tokens(&["fuel=1125899906842624", "memory=4095"]).is_ok());
    }
}
