//! Resource requests in the tool (stage 8.Lim, D-44): where a program's request comes from
//! (`@limits` on `main`, or `oxi.toml` `[limits]`), the one-place rule (`OXS-E0431`), and the
//! `limits` field of the JSON report. Value validation lives in `oxiscript_abi::limits` (shared
//! with the checker and the loader).

use crate::project::{Manifest, Run};
use crate::report::{diag_at, Diag};
use oxiscript_abi::limits::{LimitsRequest, RawValue};
use oxiscript_syntax::ast::ItemKind;
use oxiscript_syntax::parse_module;

/// Where a request was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Attribute,
    Manifest,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Attribute => "attribute",
            Source::Manifest => "oxi.toml",
        }
    }
}

/// `[limits]` of `oxi.toml` into a request. Strict: unknown keys, wrong types, zero, negative and
/// oversized values are errors (`OXS-E0430`), never silently ignored.
pub fn parse_table(t: &toml::Table) -> Result<Option<LimitsRequest>, String> {
    let mut r = LimitsRequest::default();
    for (k, v) in t {
        let raw = match v {
            toml::Value::Integer(i) if *i < 0 => RawValue::Negative,
            toml::Value::Integer(i) => RawValue::Int(u64::try_from(*i).ok()),
            toml::Value::String(s) => RawValue::Str(s.clone()),
            toml::Value::Float(_) => RawValue::Other("a float"),
            toml::Value::Boolean(_) => RawValue::Other("a boolean"),
            toml::Value::Datetime(_) => RawValue::Other("a date"),
            toml::Value::Array(_) => RawValue::Other("an array"),
            toml::Value::Table(_) => RawValue::Other("a table"),
        };
        r.set(k, &raw).map_err(|e| format!("OXS-E0430: [limits]: {e}"))?;
    }
    r.validate().map_err(|e| format!("OXS-E0430: [limits]: {e}"))?;
    Ok(Some(r).filter(|r| !r.is_empty()))
}

/// The request of the entry module's `main` attribute, if it is valid.
pub fn attribute_request(run: &Run) -> Option<LimitsRequest> {
    let src = &run.files.first()?.src;
    oxiscript_check::limits_attr::request_of_module(&parse_module(src).0, src)
}

/// The program's request and where it came from. Both present is `OXS-E0431` (see [`check`]) and
/// the lowering refuses it too; the attribute is reported then.
pub fn request(run: &Run, manifest: Option<&Manifest>) -> Option<(LimitsRequest, Source)> {
    match (attribute_request(run), manifest.and_then(|m| m.limits)) {
        (Some(a), _) => Some((a, Source::Attribute)),
        (None, Some(m)) => Some((m, Source::Manifest)),
        (None, None) => None,
    }
}

/// `OXS-E0431` when the program asks twice (attribute and `[limits]`).
pub fn check(run: &Run, manifest: &Manifest) -> Vec<Diag> {
    if manifest.limits.is_none() {
        return Vec::new();
    }
    let Some(file) = run.files.first() else { return Vec::new() };
    let (m, _) = parse_module(&file.src);
    for it in &m.items {
        let ItemKind::Fn(f) = &it.kind else { continue };
        if f.name.name != "main" || !it.export {
            continue;
        }
        if let Some(a) = it.attrs.iter().find(|a| !a.inner && a.name.name == "limits") {
            return diag_at(
                &run.files,
                a.span,
                "OXS-E0431",
                "the program asks for resources twice: `@limits` on `main` and `[limits]` in oxi.toml".to_string(),
                Vec::new(),
            )
            .into_iter()
            .collect();
        }
    }
    Vec::new()
}

/// JSON of one request (`{"fuel": 5, "pump_fuel": 9, "memory": 64, "source": "attribute"}`; `fuel`
/// is a number or the string `"unlimited"`).
pub fn json(r: &LimitsRequest, s: Source) -> serde_json::Value {
    use oxiscript_abi::limits::FuelRequest;
    let mut o = serde_json::Map::new();
    match r.fuel {
        Some(FuelRequest::Finite(n)) => {
            o.insert("fuel".into(), n.into());
        }
        Some(FuelRequest::Unlimited) => {
            o.insert("fuel".into(), "unlimited".into());
        }
        None => {}
    }
    if let Some(p) = r.pump_fuel {
        o.insert("pump_fuel".into(), p.into());
    }
    if let Some(m) = r.memory_mib {
        o.insert("memory".into(), m.into());
    }
    o.insert("source".into(), s.name().into());
    serde_json::Value::Object(o)
}
