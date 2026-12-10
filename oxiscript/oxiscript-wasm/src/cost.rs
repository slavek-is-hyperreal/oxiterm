//! Canonical compiler-owned Wasm operation cost table (stage 8.2b part 2, D-48).
//!
//! One single versioned table maps every Core Wasm instruction to its deterministic budget cost.
//! Basic-block instrumentation in [`crate::meter`] sums [`op_cost`] across each basic block and
//! emits a single in-module `budget -= block_cost` check at block entry so every execution engine
//! (`wasmi`, `wasmtime`, native `w2c2`) charges the exact same unit count and traps with
//! `OXS-E0420 out_of_fuel` at the exact same point.

use wasmparser::Operator;

/// Version of the Wasm operation cost table.
///
/// Bump this constant whenever any cost weight in [`op_cost`] changes.
pub const COST_TABLE_VERSION: u32 = 2;

/// Bytes per budget unit of the length-dependent part of `memory.copy`, `memory.fill` and
/// `memory.init` (and of a successful `memory.grow`, per 64 KiB page): the meter charges `len / 64` at run time
/// on top of the static [`op_cost`] (BA-2b2-03). 64 is also wasmi's own default, so the interpreter's
/// fuel never outruns the budget on bulk work.
pub const BULK_BYTES_PER_UNIT_SHIFT: u32 = 6;

/// Declared (non-parameter) locals per budget unit charged once at function entry (BA-2b2-04): the
/// engines zero them on every call (wasmi charges `ceil(locals / 8)` fuel for it).
pub const LOCALS_PER_UNIT: u32 = 8;

/// Static budget charged at entry for zeroing `declared_locals` locals.
#[must_use]
pub fn locals_entry_cost(declared_locals: u64) -> u64 {
    declared_locals.div_ceil(u64::from(LOCALS_PER_UNIT))
}

/// Deterministic budget cost of a single Wasm operator.
///
/// Structural delimiters (`block`, `loop`, `else`, `end`) have cost `0`: control flow work is
/// paid by `br`, `br_if`, `br_table`, `if`, `return`, `call`, `call_indirect`, and by the bodies
/// of the blocks they delimit. Because every reachable cycle in structured Wasm must traverse at
/// least one `br`/`br_if`/`br_table` back-edge (cost `>= 1`) or `call`/`call_indirect` (cost
/// `>= 2`), every loop iteration and recursive call pays a strictly positive cost.
#[must_use]
pub fn op_cost(op: &Operator<'_>) -> u64 {
    match op {
        // Pure block structure delimiters have cost `0`: control flow work is paid by `br`,
        // `br_if`, `br_table`, `if`, `return`, `call`, `call_indirect`. Because every reachable
        // cycle in structured Wasm must traverse at least one `br`/`br_if`/`br_table` back-edge
        // (cost `>= 1`) or `call`/`call_indirect` (cost `>= 2`), every loop iteration and
        // recursive call pays a strictly positive cost.
        //
        // Cost table v2 (BA-2b2-05): only the four structural delimiters are free; `nop`, `drop`,
        // `local.set` and `local.tee` cost 1 like every other executed instruction, so no
        // instruction stream (compiler output or a hand-made module put through the meter) can
        // execute an unbounded amount of work per budget unit.
        Operator::Block { .. } | Operator::Loop { .. } | Operator::Else | Operator::End => 0,
        Operator::Nop | Operator::Drop | Operator::LocalSet { .. } | Operator::LocalTee { .. } => 1,

        // Direct/indirect calls & control transfer.
        Operator::Call { .. } | Operator::ReturnCall { .. } => 2,
        Operator::CallIndirect { .. } | Operator::ReturnCallIndirect { .. } => 3,
        Operator::Unreachable
        | Operator::Br { .. }
        | Operator::BrIf { .. }
        | Operator::BrTable { .. }
        | Operator::If { .. }
        | Operator::Return
        | Operator::Select
        | Operator::TypedSelect { .. } => 1,

        // Local reads, globals, constants.
        Operator::LocalGet { .. }
        | Operator::GlobalGet { .. }
        | Operator::GlobalSet { .. }
        | Operator::I32Const { .. }
        | Operator::I64Const { .. }
        | Operator::F32Const { .. }
        | Operator::F64Const { .. } => 1,

        // Memory loads & stores (direct bounds-checked linear memory ops).
        Operator::I32Load { .. }
        | Operator::I64Load { .. }
        | Operator::F32Load { .. }
        | Operator::F64Load { .. }
        | Operator::I32Load8S { .. }
        | Operator::I32Load8U { .. }
        | Operator::I32Load16S { .. }
        | Operator::I32Load16U { .. }
        | Operator::I64Load8S { .. }
        | Operator::I64Load8U { .. }
        | Operator::I64Load16S { .. }
        | Operator::I64Load16U { .. }
        | Operator::I64Load32S { .. }
        | Operator::I64Load32U { .. }
        | Operator::I32Store { .. }
        | Operator::I64Store { .. }
        | Operator::F32Store { .. }
        | Operator::F64Store { .. }
        | Operator::I32Store8 { .. }
        | Operator::I32Store16 { .. }
        | Operator::I64Store8 { .. }
        | Operator::I64Store16 { .. }
        | Operator::I64Store32 { .. } => 1,

        // Linear memory sizing & bulk operations. `memory.grow`, `memory.copy`, `memory.fill` and
        // `memory.init` also pay a length-dependent part at run time, inserted by the meter
        // (`len >> BULK_BYTES_PER_UNIT_SHIFT`, for `memory.grow` `pages << (16 - shift)`, only after it succeeded).
        Operator::MemorySize { .. } => 1,
        Operator::MemoryGrow { .. } => 16,
        Operator::MemoryCopy { .. }
        | Operator::MemoryFill { .. }
        | Operator::MemoryInit { .. }
        | Operator::DataDrop { .. }
        | Operator::TableGet { .. }
        | Operator::TableSet { .. }
        | Operator::TableCopy { .. }
        | Operator::TableFill { .. }
        | Operator::TableInit { .. }
        | Operator::TableGrow { .. }
        | Operator::TableSize { .. }
        | Operator::ElemDrop { .. } => 4,

        // Integer divide / remainder.
        Operator::I32DivS
        | Operator::I32DivU
        | Operator::I32RemS
        | Operator::I32RemU
        | Operator::I64DivS
        | Operator::I64DivU
        | Operator::I64RemS
        | Operator::I64RemU => 2,

        // Floating-point operations with heavier hardware/softfloat cost.
        Operator::F32Div
        | Operator::F64Div
        | Operator::F32Sqrt
        | Operator::F64Sqrt
        | Operator::F32Min
        | Operator::F64Min
        | Operator::F32Max
        | Operator::F64Max
        | Operator::F32Ceil
        | Operator::F32Floor
        | Operator::F32Trunc
        | Operator::F32Nearest
        | Operator::F64Ceil
        | Operator::F64Floor
        | Operator::F64Trunc
        | Operator::F64Nearest => 3,

        // Integer ALU (including mul), basic FP add/sub/mul, comparisons, bit ops, conversions, etc.
        _ => 1,
    }
}

/// Total budget cost of one basic block's Wasm operator slice.
#[must_use]
pub fn block_cost(ops: &[Operator<'_>]) -> u64 {
    let mut sum = 0u64;
    for op in ops {
        sum = sum.saturating_add(op_cost(op));
    }
    sum
}
