//! THTML templates file loader utilities.
//!
//! Exposes helper functions to read and parse template documents from local files or strings.

use std::path::Path;
use anyhow::{Result, Context};
use oxiterm_renderer::parser::THTMLParser;
use oxiterm_proto::style::RenderMode;
use oxiterm_renderer::document::THTMLDocument;
use tracing::info;

/// Reads a THTML template file from the filesystem and parses it into a DOM document.
pub fn load_thtml_file<P: AsRef<Path>>(path: P) -> Result<THTMLDocument> {
    load_thtml_file_mode(path, RenderMode::Tui)
}

/// Largest page file read (a page is markup, not data).
pub const MAX_PAGE_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Reads a page file of at most [`MAX_PAGE_FILE_BYTES`] (checked while reading, so a file that
/// grows after a size check is still cut off).
fn read_page_capped(path: &Path) -> Result<String> {
    use std::io::Read;
    let f = std::fs::File::open(path).with_context(|| format!("Failed to read THTML file: {:?}", path))?;
    let mut buf = Vec::new();
    f.take(MAX_PAGE_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .with_context(|| format!("Failed to read THTML file: {:?}", path))?;
    if buf.len() as u64 > MAX_PAGE_FILE_BYTES {
        anyhow::bail!("THTML file {:?} is larger than {} bytes", path, MAX_PAGE_FILE_BYTES);
    }
    String::from_utf8(buf).with_context(|| format!("THTML file {:?} is not UTF-8", path))
}

/// Like [`load_thtml_file`], but resolves `@media` render-mode rules for `mode`
/// (`RenderMode::Gui` for display-list web clients).
pub fn load_thtml_file_mode<P: AsRef<Path>>(path: P, mode: RenderMode) -> Result<THTMLDocument> {
    let path = path.as_ref();
    info!("Loading THTML file: {:?}", path);

    let content = read_page_capped(path)?;

    let doc = THTMLParser::parse_with_mode(&content, mode)
        .map_err(|e| anyhow::anyhow!("THTML Parsing Error in {:?}: {}", path, e))?;
    warn_ambiguous_clickables(&doc, &path.display().to_string());

    Ok(doc)
}

pub use oxiterm_core::loader::{load_thtml_str, load_thtml_str_mode, warn_ambiguous_clickables};
