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

use crate::cost::{op_cost, COST_TABLE_VERSION};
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
    budget_global: u32,
    depth_global: u32,
    imported_funcs: u32,
    seg: &mut Vec<Operator<'_>>,
) -> Result<(), Diagnostic> {
    if seg.is_empty() {
        return Ok(());
    }
    let mut cost = 0u64;
    for op in seg.iter() {
        cost = cost.saturating_add(op_cost(op));
    }
    emit_charge(func, budget_global, cost);
    for op in seg.drain(..) {
        if is_depth_checked_call(&op, imported_funcs) {
            emit_depth_guard_and_call(func, depth_global, op)?;
        } else {
            emit_reencoded(func, op)?;
        }
    }
    Ok(())
}

fn instrument_body(
    body: &FunctionBody<'_>,
    budget_global: u32,
    depth_global: u32,
    imported_funcs: u32,
) -> Result<Function, Diagnostic> {
    let locals_reader = body
        .get_locals_reader()
        .map_err(|e| err(format!("meter: bad locals: {e}")))?;
    let mut locals = Vec::new();
    for entry in locals_reader {
        let (count, ty) = entry.map_err(|e| err(format!("meter: bad local entry: {e}")))?;
        locals.push((count, conv_val_type(ty)?));
    }
    let mut func = Function::new(locals);

    let mut ops_reader = body
        .get_operators_reader()
        .map_err(|e| err(format!("meter: bad operators: {e}")))?;
    let mut ops = Vec::new();
    while !ops_reader.eof() {
        let op = ops_reader
            .read()
            .map_err(|e| err(format!("meter: bad operator: {e}")))?;
        ops.push(op);
    }

    // Track per-frame reachability so unreachable trailing tails after `br`/`return`/`unreachable`
    // keep exact dead-code structure without emitting redundant budget checks.
    let mut frames = vec![Frame { reachable: true }];
    let mut seg: Vec<Operator<'_>> = Vec::new();

    for op in ops {
        let top_reachable = frames.last().is_some_and(|f| f.reachable);
        match &op {
            Operator::Block { .. } | Operator::Loop { .. } => {
                if top_reachable {
                    flush_segment(&mut func, budget_global, depth_global, imported_funcs, &mut seg)?;
                }
                emit_reencoded(&mut func, op)?;
                frames.push(Frame {
                    reachable: top_reachable,
                });
            }
            Operator::If { .. } => {
                if top_reachable {
                    seg.push(op);
                    flush_segment(&mut func, budget_global, depth_global, imported_funcs, &mut seg)?;
                } else {
                    emit_reencoded(&mut func, op)?;
                }
                frames.push(Frame {
                    reachable: top_reachable,
                });
            }
            Operator::Else => {
                if top_reachable {
                    flush_segment(&mut func, budget_global, depth_global, imported_funcs, &mut seg)?;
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
                    flush_segment(&mut func, budget_global, depth_global, imported_funcs, &mut seg)?;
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
                    flush_segment(&mut func, budget_global, depth_global, imported_funcs, &mut seg)?;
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
                    flush_segment(&mut func, budget_global, depth_global, imported_funcs, &mut seg)?;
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
    flush_segment(&mut func, budget_global, depth_global, imported_funcs, &mut seg)?;
    Ok(func)
}

/// Instrument a validated Core Wasm module with basic-block fuel and call-depth accounting
/// under cost table [`COST_TABLE_VERSION`]. Adds the mutable `i64` global export [`BUDGET`]
/// (`oxi_budget`) and the mutable `i32` global export [`DEPTH`] (`oxi_depth`).
pub(crate) fn instrument(wasm: &[u8]) -> Result<Vec<u8>, Diagnostic> {
    let mut imported_funcs = 0u32;
    let mut imported_globals = 0u32;
    let mut globals: Vec<(GlobalType, ConstExpr)> = Vec::new();
    let mut exports: Vec<(String, ExportKind, u32)> = Vec::new();
    let mut bodies: Vec<FunctionBody<'_>> = Vec::new();

    enum Piece<'a> {
        Raw { id: u8, data: &'a [u8] },
        Custom { name: &'a str, data: &'a [u8] },
        GlobalSlot,
        ExportSlot,
        CodeSlot,
    }
    let mut order: Vec<Piece<'_>> = Vec::new();
    let mut saw_global = false;
    let mut saw_export = false;
    let mut saw_code = false;

    for payload in Parser::new(0).parse_all(wasm) {
        let payload = payload.map_err(|e| err(format!("meter: parse failed: {e}")))?;
        match payload {
            Payload::Version { .. } | Payload::End(_) => {}
            Payload::ImportSection(r) => {
                let range = r.range();
                for imp in r.into_imports() {
                    let imp = imp.map_err(|e| err(format!("meter: bad import: {e}")))?;
                    match imp.ty {
                        TypeRef::Func(_) => imported_funcs += 1,
                        TypeRef::Global(_) => imported_globals += 1,
                        _ => {}
                    }
                }
                order.push(Piece::Raw {
                    id: SectionId::Import as u8,
                    data: &wasm[range.start as usize..range.end as usize],
                });
            }
            Payload::GlobalSection(r) => {
                saw_global = true;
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
                    globals.push((ty, expr));
                }
                order.push(Piece::GlobalSlot);
            }
            Payload::ExportSection(r) => {
                saw_export = true;
                for e in r {
                    let e = e.map_err(|er| err(format!("meter: bad export: {er}")))?;
                    if e.name == BUDGET || e.name == DEPTH {
                        return Err(err(format!("meter: module already exports `{}`", e.name)));
                    }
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
                    exports.push((e.name.to_string(), kind, e.index));
                }
                order.push(Piece::ExportSlot);
            }
            Payload::CodeSectionStart { .. } => {
                saw_code = true;
                order.push(Piece::CodeSlot);
            }
            Payload::CodeSectionEntry(body) => {
                bodies.push(body);
            }
            Payload::CustomSection(c) => {
                order.push(Piece::Custom {
                    name: c.name(),
                    data: c.data(),
                });
            }
            other => {
                if let Some((id, range)) = other.as_section() {
                    order.push(Piece::Raw {
                        id,
                        data: &wasm[range.start as usize..range.end as usize],
                    });
                }
            }
        }
    }

    let budget_global = imported_globals + globals.len() as u32;
    globals.push((
        GlobalType {
            val_type: ValType::I64,
            mutable: true,
            shared: false,
        },
        ConstExpr::i64_const(0),
    ));
    exports.push((BUDGET.to_string(), ExportKind::Global, budget_global));

    let depth_global = imported_globals + globals.len() as u32;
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
    for body in &bodies {
        let f = instrument_body(body, budget_global, depth_global, imported_funcs)?;
        cs.function(&f);
    }

    let mut out = Module::new();
    let mut emitted_global = false;
    let mut emitted_export = false;
    for p in order {
        match p {
            Piece::GlobalSlot => {
                out.section(&gs);
                emitted_global = true;
            }
            Piece::ExportSlot => {
                if !saw_global && !emitted_global {
                    out.section(&gs);
                    emitted_global = true;
                }
                out.section(&es);
                emitted_export = true;
            }
            Piece::CodeSlot => {
                if !saw_global && !emitted_global {
                    out.section(&gs);
                    emitted_global = true;
                }
                if !saw_export && !emitted_export {
                    out.section(&es);
                    emitted_export = true;
                }
                out.section(&cs);
            }
            Piece::Custom { name, data } => {
                out.section(&CustomSection {
                    name: Cow::Borrowed(name),
                    data: Cow::Borrowed(data),
                });
            }
            Piece::Raw { id, data } => {
                // Ensure Global/Export precede Start/Element/DataCount if original module omitted them.
                if !saw_global
                    && !emitted_global
                    && matches!(id, 7 | 8 | 9 | 10 | 12)
                {
                    out.section(&gs);
                    emitted_global = true;
                }
                if !saw_export && !emitted_export && matches!(id, 8 | 9 | 10 | 12) {
                    out.section(&es);
                    emitted_export = true;
                }
                out.section(&RawSection { id, data });
            }
        }
    }
    if !saw_global && !emitted_global {
        out.section(&gs);
    }
    if !saw_export && !emitted_export {
        out.section(&es);
    }
    if !saw_code && !bodies.is_empty() {
        out.section(&cs);
    }
    // Keep track of cost table version in Rust code (referenced cleanly).
    let _ = COST_TABLE_VERSION;
    let bytes = out.finish();
    if bytes.len() > (1 << 28) {
        return Err(Diagnostic::new(E_LIMIT, "instrumented module too large", None));
    }
    Ok(bytes)
}
