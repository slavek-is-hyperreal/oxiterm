//! Basic-block fuel and call-depth instrumentation over Core Wasm bytecode (stage 8.2b part 2,
//! D-48 / N5).
//!
//! Sums [`crate::cost::op_cost`] across each basic block and inserts a deterministic
//! `budget -= block_cost` check at every block entry (function entry, `loop` header / back-edge
//! targets, `if` / `else` arms, post-control-flow continuations, and before call boundaries).
//! When `budget < block_cost`, the instrumentation sets `oxi_budget = -1` and executes
//! `unreachable`, leaving `oxi_trap_kind = 0` so every host/engine (`wasmi`, `wasmtime`, native
//! `w2c2`) maps the trap to `OXS-E0420 out_of_fuel` at the exact same budget unit count.
//!
//! Around every non-import `call` and `call_indirect`, after paying the caller's basic-block
//! cost and evaluating call arguments, instrumentation enforces the shared call-depth limit
//! (`oxi_depth >= MAX_RECURSION_DEPTH - 1`, matching `wasmi`'s `CallStack` depth limit `512`
//! where the host-invoked root frame counts as frame 1, host imports do not push a Wasm frame,
//! and `return_call`/`return_call_indirect` replace the current frame without growing depth).
//! On overflow, it sets `oxi_depth = -1` and executes `unreachable` with `oxi_trap_kind = 0` so
//! every engine maps the trap to `OXS-E0421 stack_overflow` at the exact same boundary and fuel
//! count.

use crate::cost::{locals_entry_cost, op_cost, BULK_BYTES_PER_UNIT_SHIFT, COST_TABLE_VERSION};
use crate::{Diagnostic, E_LIMIT, I_INTERNAL};
use oxiscript_abi::exports::{BUDGET, DEPTH, MAX_RECURSION_DEPTH};
use std::borrow::Cow;
use wasm_encoder::reencode::{Reencode, RoundtripReencoder};
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, CustomSection, ExportKind, ExportSection, Function,
    GlobalSection, GlobalType, Instruction, Module, RawSection, SectionId, ValType,
};
use wasmparser::{ExternalKind, FunctionBody, Operator, Parser, Payload, TypeRef};

#[derive(Clone, Copy)]
struct Frame {
    reachable: bool,
}

fn err(msg: impl Into<String>) -> Diagnostic {
    Diagnostic::new(I_INTERNAL, msg, None)
}

fn conv_val_type(vt: wasmparser::ValType) -> Result<ValType, Diagnostic> {
    match vt {
        wasmparser::ValType::I32 => Ok(ValType::I32),
        wasmparser::ValType::I64 => Ok(ValType::I64),
        wasmparser::ValType::F32 => Ok(ValType::F32),
        wasmparser::ValType::F64 => Ok(ValType::F64),
        other => Err(err(format!("meter: unsupported value type {other:?}"))),
    }
}

fn emit_charge(func: &mut Function, budget_global: u32, cost: u64) {
    if cost == 0 {
        return;
    }
    let c = i64::try_from(cost).unwrap_or(i64::MAX);
    func.instruction(&Instruction::GlobalGet(budget_global));
    func.instruction(&Instruction::I64Const(c));
    func.instruction(&Instruction::I64LtS);
    func.instruction(&Instruction::If(BlockType::Empty));
    func.instruction(&Instruction::I64Const(-1));
    func.instruction(&Instruction::GlobalSet(budget_global));
    func.instruction(&Instruction::Unreachable);
    func.instruction(&Instruction::End);
    func.instruction(&Instruction::GlobalGet(budget_global));
    func.instruction(&Instruction::I64Const(c));
    func.instruction(&Instruction::I64Sub);
    func.instruction(&Instruction::GlobalSet(budget_global));
}

fn emit_reencoded(func: &mut Function, op: Operator<'_>) -> Result<(), Diagnostic> {
    let insn = RoundtripReencoder
        .instruction(op)
        .map_err(|e| err(format!("meter: reencode instruction failed: {e}")))?;
    func.instruction(&insn);
    Ok(())
}

/// Length-dependent bulk operations: the meter charges their run-time size (BA-2b2-03).
fn is_bulk(op: &Operator<'_>) -> bool {
    matches!(
        op,
        Operator::MemoryCopy { .. }
            | Operator::MemoryFill { .. }
            | Operator::MemoryInit { .. }
            | Operator::MemoryGrow { .. }
    )
}

/// The checked subtraction of `scale(s)` units from the budget (the same check as a block charge;
/// `scale` pushes the `i64` amount): `global.get B; scale; i64.lt_s; if; i64.const -1;
/// global.set B; unreachable; end; global.get B; scale; i64.sub; global.set B`.
fn emit_scaled_charge(func: &mut Function, budget_global: u32, scratch: u32, shift: i64, shl: bool) {
    let scale = |f: &mut Function| {
        f.instruction(&Instruction::LocalGet(scratch));
        f.instruction(&Instruction::I64ExtendI32U);
        f.instruction(&Instruction::I64Const(shift));
        f.instruction(if shl { &Instruction::I64Shl } else { &Instruction::I64ShrU });
    };
    func.instruction(&Instruction::GlobalGet(budget_global));
    scale(func);
    func.instruction(&Instruction::I64LtS);
    func.instruction(&Instruction::If(BlockType::Empty));
    func.instruction(&Instruction::I64Const(-1));
    func.instruction(&Instruction::GlobalSet(budget_global));
    func.instruction(&Instruction::Unreachable);
    func.instruction(&Instruction::End);
    func.instruction(&Instruction::GlobalGet(budget_global));
    scale(func);
    func.instruction(&Instruction::I64Sub);
    func.instruction(&Instruction::GlobalSet(budget_global));
}

/// Before `memory.copy`, `memory.fill` and `memory.init` the `i32` operand on top of the stack is
/// the length in bytes. The emitted sequence ([`DYN_CHARGE_LEN`] instructions; the stripper of
/// [`verify`] knows its shape) parks it in the function's first scratch local `s`, charges
/// `len >> 6` units, and puts it back: `local.set s; <scaled charge>; local.get s`. A length the
/// operation would refuse as out of bounds is still charged first (an `out_of_fuel` trap can come
/// before the bounds trap; both engines alike).
///
/// Inline on purpose (no helper function): a helper call would be a Wasm frame and change the
/// call-depth parity with wasmi.
fn emit_bulk_charge(func: &mut Function, budget_global: u32, scratch: u32) {
    func.instruction(&Instruction::LocalSet(scratch));
    emit_scaled_charge(func, budget_global, scratch, i64::from(BULK_BYTES_PER_UNIT_SHIFT), false);
    func.instruction(&Instruction::LocalGet(scratch));
}

/// `memory.grow` is charged `pages << 10` only AFTER it succeeded (pages are zeroed only then; a
/// failed grow returns -1 and costs its static price, so an allocator that probes for memory gets
/// `out_of_memory`, not `out_of_fuel`). [`GROW_LEN`] instructions, the second scratch local `r`
/// holds the result: `local.set s; local.get s; memory.grow; local.tee r; i32.const -1; i32.ne;
/// if; <scaled charge>; end; local.get r`.
fn emit_charged_grow(func: &mut Function, budget_global: u32, scratch: u32, op: Operator<'_>) -> Result<(), Diagnostic> {
    func.instruction(&Instruction::LocalSet(scratch));
    func.instruction(&Instruction::LocalGet(scratch));
    emit_reencoded(func, op)?;
    func.instruction(&Instruction::LocalTee(scratch + 1));
    func.instruction(&Instruction::I32Const(-1));
    func.instruction(&Instruction::I32Ne);
    func.instruction(&Instruction::If(BlockType::Empty));
    emit_scaled_charge(func, budget_global, scratch, i64::from(16 - BULK_BYTES_PER_UNIT_SHIFT), true);
    func.instruction(&Instruction::End);
    func.instruction(&Instruction::LocalGet(scratch + 1));
    Ok(())
}

/// Number of instructions of [`emit_bulk_charge`] (the stripper skips exactly this many).
const DYN_CHARGE_LEN: usize = 20;
/// Number of instructions of [`emit_charged_grow`], the `memory.grow` itself included.
const GROW_LEN: usize = 27;
/// Number of instructions of [`emit_charge`].
const CHARGE_LEN: usize = 12;
/// Number of instructions of the depth guard before / after the call.
const GUARD_PRE_LEN: usize = 12;
const GUARD_POST_LEN: usize = 4;

/// Per-function instrumentation context.
#[derive(Clone, Copy)]
struct Ctx {
    budget: u32,
    depth: u32,
    imported_funcs: u32,
    /// Index of the first of the two `i32` scratch locals for bulk lengths / grow results (only
    /// present when the body has bulk ops).
    scratch: u32,
}

fn is_depth_checked_call(op: &Operator<'_>, imported_funcs: u32) -> bool {
    match op {
        Operator::Call { function_index } => *function_index >= imported_funcs,
        Operator::CallIndirect { .. } => true,
        _ => false,
    }
}

fn emit_depth_guard_and_call(
    func: &mut Function,
    depth_global: u32,
    op: Operator<'_>,
) -> Result<(), Diagnostic> {
    let max_nested = i32::try_from(MAX_RECURSION_DEPTH.saturating_sub(1)).unwrap_or(i32::MAX);
    func.instruction(&Instruction::GlobalGet(depth_global));
    func.instruction(&Instruction::I32Const(max_nested));
    func.instruction(&Instruction::I32GeU);
    func.instruction(&Instruction::If(BlockType::Empty));
    func.instruction(&Instruction::I32Const(-1));
    func.instruction(&Instruction::GlobalSet(depth_global));
    func.instruction(&Instruction::Unreachable);
    func.instruction(&Instruction::End);
    func.instruction(&Instruction::GlobalGet(depth_global));
    func.instruction(&Instruction::I32Const(1));
    func.instruction(&Instruction::I32Add);
    func.instruction(&Instruction::GlobalSet(depth_global));
    emit_reencoded(func, op)?;
    func.instruction(&Instruction::GlobalGet(depth_global));
    func.instruction(&Instruction::I32Const(1));
    func.instruction(&Instruction::I32Sub);
    func.instruction(&Instruction::GlobalSet(depth_global));
    Ok(())
}

fn flush_segment(
    func: &mut Function,
    cx: Ctx,
    seg: &mut Vec<Operator<'_>>,
    entry_extra: &mut u64,
) -> Result<(), Diagnostic> {
    let extra = std::mem::take(entry_extra);
    if seg.is_empty() && extra == 0 {
        return Ok(());
    }
    let mut cost = extra;
    for op in seg.iter() {
        cost = cost.saturating_add(op_cost(op));
    }
    emit_charge(func, cx.budget, cost);
    for op in seg.drain(..) {
        if is_depth_checked_call(&op, cx.imported_funcs) {
            emit_depth_guard_and_call(func, cx.depth, op)?;
        } else if matches!(op, Operator::MemoryGrow { .. }) {
            emit_charged_grow(func, cx.budget, cx.scratch, op)?;
        } else {
            if is_bulk(&op) {
                emit_bulk_charge(func, cx.budget, cx.scratch);
            }
            emit_reencoded(func, op)?;
        }
    }
    Ok(())
}

/// Operators the meter does not understand as control flow (exceptions, GC, typed function
/// references): refused rather than metered wrongly. No engine of the ABI enables them.
fn is_unsupported_control(op: &Operator<'_>) -> bool {
    matches!(
        op,
        Operator::Try { .. }
            | Operator::Catch { .. }
            | Operator::CatchAll
            | Operator::Delegate { .. }
            | Operator::Throw { .. }
            | Operator::Rethrow { .. }
            | Operator::ThrowRef
            | Operator::TryTable { .. }
            | Operator::BrOnNull { .. }
            | Operator::BrOnNonNull { .. }
            | Operator::BrOnCast { .. }
            | Operator::BrOnCastFail { .. }
            | Operator::CallRef { .. }
            | Operator::ReturnCallRef { .. }
    )
}

fn instrument_body(
    body: &FunctionBody<'_>,
    budget_global: u32,
    depth_global: u32,
    imported_funcs: u32,
    n_params: u32,
) -> Result<Function, Diagnostic> {
    let locals_reader = body
        .get_locals_reader()
        .map_err(|e| err(format!("meter: bad locals: {e}")))?;
    let mut locals = Vec::new();
    let mut declared: u64 = 0;
    for entry in locals_reader {
        let (count, ty) = entry.map_err(|e| err(format!("meter: bad local entry: {e}")))?;
        declared += u64::from(count);
        locals.push((count, conv_val_type(ty)?));
    }
    let mut ops_reader = body
        .get_operators_reader()
        .map_err(|e| err(format!("meter: bad operators: {e}")))?;
    let mut ops = Vec::new();
    while !ops_reader.eof() {
        let op = ops_reader
            .read()
            .map_err(|e| err(format!("meter: bad operator: {e}")))?;
        if is_unsupported_control(&op) {
            return Err(err(format!("meter: unsupported operator {op:?}")));
        }
        ops.push(op);
    }
    // Two scratch `i32` locals, appended as their own group, when the body has a bulk operation.
    let has_bulk = ops.iter().any(is_bulk);
    let scratch = u32::try_from(u64::from(n_params) + declared).map_err(|_| err("meter: too many locals"))?;
    if has_bulk {
        locals.push((2, ValType::I32));
        declared += 2;
    }
    let cx = Ctx { budget: budget_global, depth: depth_global, imported_funcs, scratch };
    // Zeroing the declared locals is work every engine does on entry (BA-2b2-04): charged once,
    // with the function's first block.
    let mut entry_extra = locals_entry_cost(declared);
    let mut func = Function::new(locals);

    // Track per-frame reachability so unreachable trailing tails after `br`/`return`/`unreachable`
    // keep exact dead-code structure without emitting redundant budget checks.
    let mut frames = vec![Frame { reachable: true }];
    let mut seg: Vec<Operator<'_>> = Vec::new();

    for op in ops {
        if frames.is_empty() {
            return Err(err("meter: operator after the end of the function body"));
        }
        let top_reachable = frames.last().is_some_and(|f| f.reachable);
        match &op {
            Operator::Block { .. } | Operator::Loop { .. } => {
                if top_reachable {
                    flush_segment(&mut func, cx, &mut seg, &mut entry_extra)?;
                }
                emit_reencoded(&mut func, op)?;
                frames.push(Frame {
                    reachable: top_reachable,
                });
            }
            Operator::If { .. } => {
                if top_reachable {
                    seg.push(op);
                    flush_segment(&mut func, cx, &mut seg, &mut entry_extra)?;
                } else {
                    emit_reencoded(&mut func, op)?;
                }
                frames.push(Frame {
                    reachable: top_reachable,
                });
            }
            Operator::Else => {
                if top_reachable {
                    flush_segment(&mut func, cx, &mut seg, &mut entry_extra)?;
                }
                emit_reencoded(&mut func, op)?;
                let parent_reachable = frames
                    .len()
                    .checked_sub(2)
                    .and_then(|i| frames.get(i))
                    .is_some_and(|f| f.reachable);
                if let Some(top) = frames.last_mut() {
                    top.reachable = parent_reachable;
                }
            }
            Operator::End => {
                if top_reachable {
                    flush_segment(&mut func, cx, &mut seg, &mut entry_extra)?;
                }
                emit_reencoded(&mut func, op)?;
                frames.pop();
            }
            Operator::Br { .. }
            | Operator::BrTable { .. }
            | Operator::Return
            | Operator::Unreachable
            | Operator::ReturnCall { .. }
            | Operator::ReturnCallIndirect { .. } => {
                if top_reachable {
                    seg.push(op);
                    flush_segment(&mut func, cx, &mut seg, &mut entry_extra)?;
                    if let Some(top) = frames.last_mut() {
                        top.reachable = false;
                    }
                } else {
                    emit_reencoded(&mut func, op)?;
                }
            }
            Operator::BrIf { .. } | Operator::Call { .. } | Operator::CallIndirect { .. } => {
                if top_reachable {
                    seg.push(op);
                    flush_segment(&mut func, cx, &mut seg, &mut entry_extra)?;
                } else {
                    emit_reencoded(&mut func, op)?;
                }
            }
            _ => {
                if top_reachable {
                    seg.push(op);
                } else {
                    emit_reencoded(&mut func, op)?;
                }
            }
        }
    }
    flush_segment(&mut func, cx, &mut seg, &mut entry_extra)?;
    Ok(func)
}

enum Piece<'a> {
    Raw { id: u8, data: &'a [u8] },
    Custom { name: &'a str, data: &'a [u8] },
    GlobalSlot,
    ExportSlot,
    CodeSlot,
}

/// A module split into the pieces the meter rewrites (globals, exports, code) and the ones it
/// copies byte for byte, in their original order.
struct Parsed<'a> {
    imported_funcs: u32,
    imported_globals: u32,
    globals: Vec<(GlobalType, ConstExpr)>,
    /// `(name, kind, index)` in export-section order.
    exports: Vec<(String, ExportKind, u32)>,
    bodies: Vec<FunctionBody<'a>>,
    /// Parameter count of every defined function (function section order).
    params: Vec<u32>,
    order: Vec<Piece<'a>>,
    saw_global: bool,
    saw_export: bool,
    saw_code: bool,
}

fn parse(wasm: &[u8]) -> Result<Parsed<'_>, Diagnostic> {
    let mut p = Parsed {
        imported_funcs: 0,
        imported_globals: 0,
        globals: Vec::new(),
        exports: Vec::new(),
        bodies: Vec::new(),
        params: Vec::new(),
        order: Vec::new(),
        saw_global: false,
        saw_export: false,
        saw_code: false,
    };
    let mut type_params: Vec<u32> = Vec::new();
    for payload in Parser::new(0).parse_all(wasm) {
        let payload = payload.map_err(|e| err(format!("meter: parse failed: {e}")))?;
        match payload {
            Payload::Version { .. } | Payload::End(_) => {}
            Payload::TypeSection(r) => {
                let range = r.range();
                for t in r.into_iter_err_on_gc_types() {
                    let t = t.map_err(|e| err(format!("meter: bad type: {e}")))?;
                    type_params.push(u32::try_from(t.params().len()).map_err(|_| err("meter: too many params"))?);
                }
                p.order.push(Piece::Raw {
                    id: SectionId::Type as u8,
                    data: &wasm[range.start as usize..range.end as usize],
                });
            }
            Payload::FunctionSection(r) => {
                let range = r.range();
                for t in r {
                    let t = t.map_err(|e| err(format!("meter: bad function: {e}")))?;
                    let n = type_params
                        .get(t as usize)
                        .copied()
                        .ok_or_else(|| err("meter: function type index out of range"))?;
                    p.params.push(n);
                }
                p.order.push(Piece::Raw {
                    id: SectionId::Function as u8,
                    data: &wasm[range.start as usize..range.end as usize],
                });
            }
            Payload::ImportSection(r) => {
                let range = r.range();
                for imp in r.into_imports() {
                    let imp = imp.map_err(|e| err(format!("meter: bad import: {e}")))?;
                    match imp.ty {
                        TypeRef::Func(_) => p.imported_funcs += 1,
                        TypeRef::Global(_) => p.imported_globals += 1,
                        _ => {}
                    }
                }
                p.order.push(Piece::Raw {
                    id: SectionId::Import as u8,
                    data: &wasm[range.start as usize..range.end as usize],
                });
            }
            Payload::GlobalSection(r) => {
                p.saw_global = true;
                for g in r {
                    let g = g.map_err(|e| err(format!("meter: bad global: {e}")))?;
                    let ty = GlobalType {
                        val_type: conv_val_type(g.ty.content_type)?,
                        mutable: g.ty.mutable,
                        shared: g.ty.shared,
                    };
                    let expr = RoundtripReencoder
                        .const_expr(g.init_expr)
                        .map_err(|e| err(format!("meter: bad global init: {e}")))?;
                    p.globals.push((ty, expr));
                }
                p.order.push(Piece::GlobalSlot);
            }
            Payload::ExportSection(r) => {
                p.saw_export = true;
                for e in r {
                    let e = e.map_err(|er| err(format!("meter: bad export: {er}")))?;
                    let kind = match e.kind {
                        ExternalKind::Func => ExportKind::Func,
                        ExternalKind::Table => ExportKind::Table,
                        ExternalKind::Memory => ExportKind::Memory,
                        ExternalKind::Global => ExportKind::Global,
                        ExternalKind::Tag => ExportKind::Tag,
                        ExternalKind::FuncExact => {
                            return Err(err("meter: FuncExact export is unsupported"));
                        }
                    };
                    p.exports.push((e.name.to_string(), kind, e.index));
                }
                p.order.push(Piece::ExportSlot);
            }
            Payload::CodeSectionStart { .. } => {
                p.saw_code = true;
                p.order.push(Piece::CodeSlot);
            }
            Payload::CodeSectionEntry(body) => {
                p.bodies.push(body);
            }
            Payload::CustomSection(c) => {
                p.order.push(Piece::Custom {
                    name: c.name(),
                    data: c.data(),
                });
            }
            other => {
                if let Some((id, range)) = other.as_section() {
                    p.order.push(Piece::Raw {
                        id,
                        data: &wasm[range.start as usize..range.end as usize],
                    });
                }
            }
        }
    }
    if p.params.len() != p.bodies.len() {
        return Err(err("meter: function and code section counts differ"));
    }
    Ok(p)
}

fn assemble(p: &Parsed<'_>, gs: &GlobalSection, es: &ExportSection, cs: &CodeSection) -> Vec<u8> {
    let mut out = Module::new();
    let mut emitted_global = false;
    let mut emitted_export = false;
    for piece in &p.order {
        match piece {
            Piece::GlobalSlot => {
                out.section(gs);
                emitted_global = true;
            }
            Piece::ExportSlot => {
                if !p.saw_global && !emitted_global {
                    out.section(gs);
                    emitted_global = true;
                }
                out.section(es);
                emitted_export = true;
            }
            Piece::CodeSlot => {
                if !p.saw_global && !emitted_global {
                    out.section(gs);
                    emitted_global = true;
                }
                if !p.saw_export && !emitted_export {
                    out.section(es);
                    emitted_export = true;
                }
                out.section(cs);
            }
            Piece::Custom { name, data } => {
                out.section(&CustomSection {
                    name: Cow::Borrowed(name),
                    data: Cow::Borrowed(data),
                });
            }
            Piece::Raw { id, data } => {
                // Ensure Global/Export precede Start/Element/DataCount if original module omitted them.
                if !p.saw_global && !emitted_global && matches!(id, 7 | 8 | 9 | 10 | 12) {
                    out.section(gs);
                    emitted_global = true;
                }
                if !p.saw_export && !emitted_export && matches!(id, 8 | 9 | 10 | 12) {
                    out.section(es);
                    emitted_export = true;
                }
                out.section(&RawSection { id: *id, data });
            }
        }
    }
    if !p.saw_global && !emitted_global {
        out.section(gs);
    }
    if !p.saw_export && !emitted_export {
        out.section(es);
    }
    if !p.saw_code && !p.bodies.is_empty() {
        out.section(cs);
    }
    out.finish()
}

/// Instrument a validated Core Wasm module with basic-block fuel and call-depth accounting
/// under cost table [`COST_TABLE_VERSION`]. Adds the mutable `i64` global export [`BUDGET`]
/// (`oxi_budget`) and the mutable `i32` global export [`DEPTH`] (`oxi_depth`).
///
/// The guarantee holds for ANY valid input module, not only compiler output: every executed
/// instruction except the structural `block`/`loop`/`else`/`end` costs at least one unit, bulk
/// memory operations pay for their length, function entry pays for zeroing its locals, and the
/// input cannot reference the two added globals (they get indices past its own).
pub fn instrument(wasm: &[u8]) -> Result<Vec<u8>, Diagnostic> {
    let p = parse(wasm)?;
    if p.exports.iter().any(|(n, _, _)| n == BUDGET || n == DEPTH) {
        return Err(err(format!("meter: module already exports `{BUDGET}` or `{DEPTH}`")));
    }
    let mut globals = p.globals.clone();
    let mut exports = p.exports.clone();
    let budget_global = p.imported_globals + globals.len() as u32;
    globals.push((
        GlobalType {
            val_type: ValType::I64,
            mutable: true,
            shared: false,
        },
        ConstExpr::i64_const(0),
    ));
    exports.push((BUDGET.to_string(), ExportKind::Global, budget_global));

    let depth_global = p.imported_globals + globals.len() as u32;
    globals.push((
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        ConstExpr::i32_const(0),
    ));
    exports.push((DEPTH.to_string(), ExportKind::Global, depth_global));

    let mut gs = GlobalSection::new();
    for (ty, expr) in &globals {
        gs.global(*ty, expr);
    }
    let mut es = ExportSection::new();
    for (name, kind, idx) in &exports {
        es.export(name, *kind, *idx);
    }
    let mut cs = CodeSection::new();
    for (body, n_params) in p.bodies.iter().zip(&p.params) {
        let f = instrument_body(body, budget_global, depth_global, p.imported_funcs, *n_params)?;
        cs.function(&f);
    }
    // Keep track of cost table version in Rust code (referenced cleanly).
    let _ = COST_TABLE_VERSION;
    let bytes = assemble(&p, &gs, &es, &cs);
    if bytes.len() > (1 << 28) {
        return Err(Diagnostic::new(E_LIMIT, "instrumented module too large", None));
    }
    Ok(bytes)
}

/// Undo [`instrument_body`] on one body of an instrumented module: drop the scratch locals and
/// every charge / depth-guard sequence. Loose on purpose (it skips fixed instruction counts):
/// [`verify`] only accepts a module when re-instrumenting the result gives the same bytes.
fn strip_body(body: &FunctionBody<'_>, b: u32, d: u32, n_params: u32) -> Result<Function, String> {
    let mut locals: Vec<(u32, ValType)> = Vec::new();
    for entry in body.get_locals_reader().map_err(|e| e.to_string())? {
        let (count, ty) = entry.map_err(|e| e.to_string())?;
        locals.push((count, conv_val_type(ty).map_err(|e| e.message.clone())?));
    }
    let mut rd = body.get_operators_reader().map_err(|e| e.to_string())?;
    let mut ops = Vec::new();
    while !rd.eof() {
        ops.push(rd.read().map_err(|e| e.to_string())?);
    }
    let has_bulk = ops.iter().any(is_bulk);
    if has_bulk {
        match locals.pop() {
            Some((2, ValType::I32)) => {}
            _ => return Err("bulk operation without the meter's scratch locals".into()),
        }
    }
    let declared: u64 = locals.iter().map(|(c, _)| u64::from(*c)).sum();
    let scratch = u64::from(n_params) + declared;
    let mut f = Function::new(locals);
    let mut i = 0;
    while i < ops.len() {
        match &ops[i] {
            Operator::GlobalGet { global_index } if *global_index == b => i += CHARGE_LEN,
            Operator::GlobalGet { global_index } if *global_index == d => {
                let call = ops.get(i + GUARD_PRE_LEN).ok_or("truncated depth guard")?.clone();
                emit_reencoded(&mut f, call).map_err(|e| e.message.clone())?;
                i += GUARD_PRE_LEN + 1 + GUARD_POST_LEN;
            }
            Operator::LocalSet { local_index } if has_bulk && u64::from(*local_index) == scratch => {
                if matches!(ops.get(i + 2), Some(Operator::MemoryGrow { .. })) {
                    emit_reencoded(&mut f, ops[i + 2].clone()).map_err(|e| e.message.clone())?;
                    i += GROW_LEN;
                } else {
                    i += DYN_CHARGE_LEN;
                }
            }
            op => {
                emit_reencoded(&mut f, op.clone()).map_err(|e| e.message.clone())?;
                i += 1;
            }
        }
    }
    if i != ops.len() {
        return Err("instrumentation sequence runs past the end of a body".into());
    }
    Ok(f)
}

/// Check that `wasm` is exactly what [`instrument`] makes of some valid module (BA-2b2-02).
///
/// Executors that rely on the in-module counters (the native w2c2 path has no fuel of its own)
/// must not trust a module's `oxi_budget`/`oxi_depth` exports: a hand-made module can export
/// them and never charge, or charge nothing for a loop. `verify` strips the instrumentation,
/// validates the stripped module (so it cannot refer to the counters or the scratch locals) and
/// re-instruments it: only a byte-identical result is accepted. Soundness rests on that equality,
/// not on the stripper: anything accepted IS meter output.
pub fn verify(wasm: &[u8]) -> Result<(), String> {
    let p = parse(wasm).map_err(|e| e.message)?;
    let n = p.exports.len();
    let ng = p.imported_globals + p.globals.len() as u32;
    if n < 2 || p.globals.len() < 2 {
        return Err(format!("module has no `{BUDGET}`/`{DEPTH}` counters (not instrumented by the compiler's meter)"));
    }
    let (b, d) = (ng - 2, ng - 1);
    let ok_exports = matches!(&p.exports[n - 2], (name, ExportKind::Global, i) if name == BUDGET && *i == b)
        && matches!(&p.exports[n - 1], (name, ExportKind::Global, i) if name == DEPTH && *i == d);
    if !ok_exports {
        return Err(format!("`{BUDGET}`/`{DEPTH}` are not the meter's trailing global exports"));
    }
    let mut gs = GlobalSection::new();
    for (ty, expr) in &p.globals[..p.globals.len() - 2] {
        gs.global(*ty, expr);
    }
    let mut es = ExportSection::new();
    for (name, kind, idx) in &p.exports[..n - 2] {
        es.export(name, *kind, *idx);
    }
    let mut cs = CodeSection::new();
    for (body, n_params) in p.bodies.iter().zip(&p.params) {
        cs.function(&strip_body(body, b, d, *n_params)?);
    }
    let stripped = assemble(&p, &gs, &es, &cs);
    crate::validate_for(&stripped, oxiscript_abi::target::Target::Server)
        .map_err(|e| format!("module without its counters is not valid Wasm: {e}"))?;
    let again = instrument(&stripped).map_err(|e| e.message)?;
    if again != wasm {
        return Err("module's fuel/depth instrumentation differs from the meter's (tampered or foreign)".into());
    }
    Ok(())
}
