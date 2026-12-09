//! `url` (MIT OR Apache-2.0): WHATWG URL parser, resolver, and query inspector (`no_std`).

#[oxi_bindgen::module(name = "url")]
pub mod bindings {
    use alloc::format;
    use alloc::string::{String, ToString};
    use alloc::vec::Vec;
    use url::Url;

    #[oxi::export(eq)]
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct ParsedUrl {
        pub scheme: String,
        pub host: String,
        pub port: Option<u16>,
        pub path: String,
        pub query: Option<String>,
        pub fragment: Option<String>,
        pub href: String,
    }

    #[oxi::export(eq)]
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct QueryParam {
        pub key: String,
        pub value: String,
    }

    /// Parse an absolute URL according to the WHATWG URL Standard.
    #[oxi::export]
    pub fn parse(raw: &str) -> Result<ParsedUrl, String> {
        let u = Url::parse(raw).map_err(|e| format!("invalid URL: {e}"))?;
        Ok(ParsedUrl {
            scheme: u.scheme().to_string(),
            host: u.host_str().unwrap_or("").to_string(),
            port: u.port(),
            path: u.path().to_string(),
            query: u.query().map(ToString::to_string),
            fragment: u.fragment().map(ToString::to_string),
            href: u.as_str().to_string(),
        })
    }

    /// Resolve relative reference `rel` against `baseUrl`.
    #[oxi::export]
    pub fn join(base_url: &str, rel: &str) -> Result<String, String> {
        let b = Url::parse(base_url).map_err(|e| format!("invalid base URL: {e}"))?;
        let joined = b.join(rel).map_err(|e| format!("URL join failed: {e}"))?;
        Ok(joined.into())
    }

    /// Extract query `key=value` pairs decoded from application/x-www-form-urlencoded.
    #[oxi::export]
    pub fn query_pairs(raw_url: &str) -> Result<Vec<QueryParam>, String> {
        let u = Url::parse(raw_url).map_err(|e| format!("invalid URL: {e}"))?;
        Ok(u.query_pairs()
            .map(|(k, v)| QueryParam {
                key: k.into_owned(),
                value: v.into_owned(),
            })
            .collect())
    }
}

pub use bindings::*;
