// The runtime is iterative and uses almost no shadow stack, so the wasm
// artefact asks for a 64 KiB one (Rust's default is 1 MiB, which would make
// the initial linear memory ~17 pages for nothing).
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // `no-default-stack`: set by a bigger blob that links this crate (`oxiscript-rtbridge`) and chooses its own stack
    // size (the last `-zstack-size` on the link line wins, so this one must not be emitted).
    let own_stack = std::env::var_os("CARGO_FEATURE_NO_DEFAULT_STACK").is_none();
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        if own_stack {
            println!("cargo:rustc-link-arg-cdylib=-zstack-size=65536");
        }
        println!("cargo:rustc-link-arg-cdylib=--export=__heap_base");
    }
}
