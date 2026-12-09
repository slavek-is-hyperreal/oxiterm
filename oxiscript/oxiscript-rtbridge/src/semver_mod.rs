//! `semver` (MIT OR Apache-2.0): Cargo-flavor Semantic Versioning parser and comparator (`no_std`).

#[oxi_bindgen::module(name = "semver")]
pub mod bindings {
    use alloc::format;
    use alloc::string::{String, ToString};
    use alloc::vec::Vec;
    use core::cmp::Ordering;
    use semver::{Version, VersionReq};

    #[oxi::export(eq)]
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct SemVer {
        pub major: u64,
        pub minor: u64,
        pub patch: u64,
        pub pre: String,
        pub build: String,
    }

    /// Parse a Semantic Version string.
    #[oxi::export]
    pub fn parse(version_str: &str) -> Result<SemVer, String> {
        let v = Version::parse(version_str).map_err(|e| format!("invalid semver: {e}"))?;
        Ok(SemVer {
            major: v.major,
            minor: v.minor,
            patch: v.patch,
            pre: v.pre.to_string(),
            build: v.build.to_string(),
        })
    }

    /// Whether `versionStr` satisfies Cargo requirement `reqStr` (e.g. `"^1.2, <2.0"`).
    #[oxi::export]
    pub fn matches(req_str: &str, version_str: &str) -> Result<bool, String> {
        let req = VersionReq::parse(req_str).map_err(|e| format!("invalid req: {e}"))?;
        let ver = Version::parse(version_str).map_err(|e| format!("invalid version: {e}"))?;
        Ok(req.matches(&ver))
    }

    /// Compare two versions (`-1`, `0`, `1`).
    #[oxi::export]
    pub fn compare(a: &str, b: &str) -> Result<i32, String> {
        let va = Version::parse(a).map_err(|e| format!("invalid version `a`: {e}"))?;
        let vb = Version::parse(b).map_err(|e| format!("invalid version `b`: {e}"))?;
        Ok(match va.cmp(&vb) {
            Ordering::Less => -1,
            Ordering::Equal => 0,
            Ordering::Greater => 1,
        })
    }

    /// Highest version from `candidates` matching `reqStr`, or `null`.
    #[allow(clippy::needless_pass_by_value)]
    #[oxi::export]
    pub fn max_matching(req_str: &str, candidates: Vec<String>) -> Result<Option<String>, String> {
        let req = VersionReq::parse(req_str).map_err(|e| format!("invalid req: {e}"))?;
        let mut best: Option<Version> = None;
        for c in &candidates {
            let v = Version::parse(c).map_err(|e| format!("invalid candidate `{c}`: {e}"))?;
            if req.matches(&v) && best.as_ref().is_none_or(|b| v > *b) {
                best = Some(v);
            }
        }
        Ok(best.map(|v| v.to_string()))
    }
}

pub use bindings::*;
