//! `regex` (MIT OR Apache-2.0): linear-time matching + compiled `CompiledRegex` handles.

#[oxi_bindgen::module(name = "regex")]
pub mod bindings {
    use alloc::format;
    use alloc::string::{String, ToString};
    use alloc::vec::Vec;
    use oxi_bindgen::{Oxi, OxiFn};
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

    /// Whether `pattern` matches somewhere in `text`. `Err` carries the regex syntax error.
    #[oxi::export]
    pub fn is_match(pattern: &str, text: &str) -> Result<bool, String> {
        Ok(compile(pattern)?.is_match(text))
    }

    /// The text of the leftmost match, `null` when there is none.
    #[oxi::export]
    pub fn find(pattern: &str, text: &str) -> Result<Option<String>, String> {
        Ok(compile(pattern)?.find(text).map(|m| m.as_str().to_string()))
    }

    /// Replaces every match; `$1`, `${name}` in `replacement` expand capture groups.
    #[oxi::export]
    pub fn replace_all(pattern: &str, text: &str, replacement: &str) -> Result<String, String> {
        Ok(compile(pattern)?
            .replace_all(text, replacement)
            .into_owned())
    }

    /// A compiled regular expression kept across calls; call `deinit()` when done.
    #[oxi::export(class)]
    pub struct CompiledRegex {
        inner: Regex,
    }

    #[oxi::export]
    impl CompiledRegex {
        /// Compile `pattern` with strict NFA/DFA size limits.
        #[oxi::export]
        pub fn compile_new(pattern: &str) -> Result<Self, String> {
            Ok(Self { inner: compile(pattern)? })
        }

        /// Whether the compiled regex matches anywhere in `text`.
        #[oxi::export]
        pub fn matches(&self, text: &str) -> bool {
            self.inner.is_match(text)
        }

        /// Find the leftmost match in `text`, or `null`.
        #[oxi::export]
        pub fn find_first(&self, text: &str) -> Option<String> {
            self.inner.find(text).map(|m| m.as_str().to_string())
        }

        /// Find all non-overlapping matches in `text`.
        #[oxi::export]
        pub fn find_all(&self, text: &str) -> Vec<String> {
            self.inner
                .find_iter(text)
                .map(|m| m.as_str().to_string())
                .collect()
        }

        /// Split `text` by matches of the compiled pattern.
        #[oxi::export]
        pub fn split_text(&self, text: &str) -> Vec<String> {
            self.inner.split(text).map(ToString::to_string).collect()
        }

        /// Replace all matches in `text` with `replacement`.
        #[oxi::export]
        pub fn replace_every(&self, text: &str, replacement: &str) -> String {
            self.inner.replace_all(text, replacement).into_owned()
        }

        /// Invoke `visitor(matchText, index)` for each match until it returns `false`; returns visited count.
        #[oxi::export]
        pub fn visit_matches(
            &self,
            oxi: &mut Oxi<'_>,
            text: &str,
            visitor: OxiFn<'_, (String, i32), bool>,
        ) -> i32 {
            let mut count = 0i32;
            for m in self.inner.find_iter(text) {
                let keep_going = visitor.call(oxi, (m.as_str(), count));
                count += 1;
                if !keep_going {
                    break;
                }
            }
            count
        }
    }
}

pub use bindings::*;
