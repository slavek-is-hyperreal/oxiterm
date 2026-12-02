//! The THTML parser (markup, `<style>` TCSS, `<script>` extraction), in both render modes.
#![no_main]
use libfuzzer_sys::fuzz_target;
use oxiterm_proto::style::RenderMode;
use oxiterm_renderer::parser::THTMLParser;

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else { return };
    let _ = THTMLParser::parse(src);
    let _ = THTMLParser::parse_with_mode(src, RenderMode::Gui);
});
