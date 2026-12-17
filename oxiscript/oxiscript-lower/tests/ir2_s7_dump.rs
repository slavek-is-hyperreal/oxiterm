mod common;
use common::*;
use oxiscript_lower::{compile_program, Options};
#[test]
fn dump() {
    let Some(p) = std::env::var_os("OXI_S7_SRC") else { return };
    let src = std::fs::read_to_string(p).unwrap();
    let o = Options { runtime: oxiscript_wasm::RuntimeMode::Linked, lower_all: true, opt_level: 1, ..Options::default() };
    let mut l = oxiscript_check::MapLoader::default();
    let out = compile_program("main", &src, &mut l, &interfaces(), &o).map_err(|d| show_diags(&d)).unwrap();
    let text = oxiscript_ir::print::print_module(&out.module);
    if let Some(f) = std::env::var_os("OXI_S7_FN") {
        let f = f.to_string_lossy().to_string();
        let mut on = false;
        for l in text.lines() {
            if l.starts_with("func ") { on = l.contains(&f); }
            if on { println!("{l}"); }
        }
    } else { println!("{text}"); }
}
