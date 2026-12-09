//! Export metadata table descriptors (checked against `oxiscript-ir` at build/test time).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetaTy {
    Void,
    Bool,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    Str,
    Bytes,
    Array(&'static MetaTy),
    Fn(&'static [MetaTy], &'static [MetaTy]),
}

#[derive(Clone, Copy, Debug)]
pub struct ExportMeta {
    pub field: &'static str,
    pub params: &'static [MetaTy],
    pub ret: MetaTy,
}
