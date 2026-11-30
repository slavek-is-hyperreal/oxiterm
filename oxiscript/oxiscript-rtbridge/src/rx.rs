//! `regex` (MIT OR Apache-2.0): `is_match` / `find` / `replace_all` over strings.
//!
//! # `ReDoS` decision (D-14, roadmap 8.N)
//!
//! The `regex` crate matches in time linear in the haystack (finite automata, no
//! backtracking blow-up), and every Wasm instruction it executes is fuel-metered like the
//! rest of the program, so a hostile pattern or haystack is bounded twice: algorithmically
//! (`O(pattern * haystack)`) and by the host's per-call fuel. Compilation is bounded by the
//! explicit limits below (the crate default is 10 MiB, too much for a 16 MiB guest heap).

use alloc::format;
use alloc::string::{String, ToString};
use regex::{Regex, RegexBuilder};

/// Upper bound of the compiled program size (bytes).
pub const SIZE_LIMIT: usize = 1 << 20;
/// Upper bound of the lazy DFA cache (bytes).
pub const DFA_SIZE_LIMIT: usize = 1 << 20;
/// Upper bound of the nesting depth of the pattern.
pub const NEST_LIMIT: u32 = 64;

/// Compile with the limits above. Errors are the crate's own (`regex parse error ...`).
pub fn compile(pattern: &str) -> Result<Regex, String> {
    RegexBuilder::new(pattern)
        .size_limit(SIZE_LIMIT)
        .dfa_size_limit(DFA_SIZE_LIMIT)
        .nest_limit(NEST_LIMIT)
        .build()
        .map_err(|e| format!("invalid regex: {e}"))
}

pub fn is_match(pattern: &str, text: &str) -> Result<bool, String> {
    Ok(compile(pattern)?.is_match(text))
}

/// The text of the leftmost match, `None` when there is none.
pub fn find(pattern: &str, text: &str) -> Result<Option<String>, String> {
    Ok(compile(pattern)?.find(text).map(|m| m.as_str().to_string()))
}

/// Replace every match; `$1`, `${name}` in `replacement` expand capture groups (the crate's rule).
pub fn replace_all(pattern: &str, text: &str, replacement: &str) -> Result<String, String> {
    Ok(compile(pattern)?
        .replace_all(text, replacement)
        .into_owned())
}

#[cfg(target_arch = "wasm32")]
mod exports {
    use super::*;
    use crate::glue::{ret_opt_string, ret_scalar, ret_string, text};

    /// # Safety
    /// Both ranges are live strings of the caller.
    #[no_mangle]
    pub unsafe extern "C" fn oxb_regex_is_match(p: u32, pl: u32, t: u32, tl: u32) -> i32 {
        ret_scalar(is_match(text(p, pl), text(t, tl)).map(i32::from))
    }
    /// # Safety
    /// As above.
    #[no_mangle]
    pub unsafe extern "C" fn oxb_regex_find(p: u32, pl: u32, t: u32, tl: u32) -> i32 {
        ret_opt_string(find(text(p, pl), text(t, tl)))
    }
    /// # Safety
    /// As above.
    #[no_mangle]
    pub unsafe extern "C" fn oxb_regex_replace_all(
        p: u32,
        pl: u32,
        t: u32,
        tl: u32,
        r: u32,
        rl: u32,
    ) -> i32 {
        ret_string(replace_all(text(p, pl), text(t, tl), text(r, rl)))
    }
}
