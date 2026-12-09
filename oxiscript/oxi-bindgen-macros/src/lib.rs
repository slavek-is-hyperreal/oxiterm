//! Procedural macros `#[oxi::module]` and `#[oxi::export]` for `oxi-bindgen`.

use proc_macro::TokenStream;

mod gen;

/// Define an OxiScript-exported Rust module.
///
/// Generates:
/// - Wasm ABI C wrapper functions (`oxb_<module>_*`) handling pointer/wire conversions,
///   object handle tables with `deinit`, callbacks with `&Oxi<'_>`/`&mut Oxi<'_>`, and generics.
/// - `pub const OXS_SHIM: &str` containing the complete `OxiScript` (`.oxs`) shim module.
/// - `pub const OXS_EXPORTS: &[oxi_bindgen::meta::ExportMeta]` describing every generated symbol.
#[proc_macro_attribute]
pub fn module(attr: TokenStream, item: TokenStream) -> TokenStream {
    gen::expand_module(attr.into(), item.into()).into()
}

/// Mark a free function, struct, class, enum, or `impl` method for `OxiScript` export.
///
/// Inside `#[oxi::module]`, this attribute is consumed by the module macro.
/// When applied standalone to a free function, it emits a single `oxb_local_<fn>` wrapper.
#[proc_macro_attribute]
pub fn export(attr: TokenStream, item: TokenStream) -> TokenStream {
    gen::expand_standalone_export(attr.into(), item.into()).into()
}
