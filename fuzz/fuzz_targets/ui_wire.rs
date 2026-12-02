//! The OxiUI display-list wire decoder (`oxiterm-renderer/src/render/wire.rs`, shared by the native
//! and the web client). Never panics; a decoded list re-encodes and decodes again.
#![no_main]
use libfuzzer_sys::fuzz_target;
use oxiterm_renderer::render::wire;

fuzz_target!(|data: &[u8]| {
    if let Ok(list) = wire::decode(data) {
        let again = wire::encode(&list);
        wire::decode(&again).expect("an encoded display list must decode");
    }
});
