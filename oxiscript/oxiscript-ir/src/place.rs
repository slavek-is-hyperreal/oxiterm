//! Where the value of an IR value lives at run time, before slots are assigned (spec 4.3, stage 8.IR2 slice S2).

use crate::ValueId;

/// The placement of one value: what the code generator does with its definition and its reads.
///
/// A backend computes it per function (for the Wasm backend: `oxiscript-wasm` `place_wasm`); it is the part of
/// "register allocation" that does not depend on how many slots there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Rematerialised at every use: a constant (`const`, `null`, `uninit`, `str.const`), today's peephole rule A.
    Remat,
    /// Never stored: produced and consumed on the operand stack (peephole rule B).
    Stack,
    /// Written by a `local.tee` where its first use follows the definition directly, read from its slot afterwards
    /// (rule C).
    Tee,
    /// Reads are reads of another value: a copy with a single definition (rule D).
    Alias(ValueId),
    /// Needs a storage slot of its own (in S2: one Wasm local per value, numbered as in v1).
    Slot,
    /// Never read: the definition is dropped, with the push that fed it when that is a plain `get` or constant.
    Drop,
}
