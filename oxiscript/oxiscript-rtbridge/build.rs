// Same shape as `oxiscript-rc/build.rs`: a small shadow stack (bigger than the bare
// runtime's 64 KiB because regex/serde_json recurse) and the exported `__heap_base`
// the linker (`oxiscript-wasm/src/link.rs`) reads to place program data.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg-cdylib=-zstack-size=131072");
        println!("cargo:rustc-link-arg-cdylib=--export=__heap_base");
    }
}
