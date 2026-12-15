//! Linear-region fuel and call-depth instrumentation over Core Wasm bytecode (stage 8.2b part 2,
//! D-48 / N5).
//!
//! Sums [`crate::cost::op_cost`] across linear segments inside each function, keeping the budget
//! in a function-local `i64` variable (register-allocated by native C compilers) and subtracting
//! each segment's exact cost without branching (`b -= cost`).
//!
//! Checks `b < 0` with a single signed comparison and a cold `unreachable` trap block (`oxi_budget = -1`)
//! only at loop headers, once before the first `global.set` in a function, at function exits
//! (`return` / `return_call` / `unreachable` / reachable body `end`), before `memory.grow`, every
//! `32_768` unchecked units, and in a single combined `(depth >= 511) | (b < 0)` guard at
//! non-import call sites (running the fuel check first on the cold path, then trapping on depth
//! only if `depth >= 511`). The local budget is synchronized with the global
//! `oxi_budget` only at function entry, around `call` / `call_indirect`, at returns/tail calls, and
//! on traps — eliminating `global.get`/`global.set` and per-block branches from hot loops while
//! preserving exact unit counts and deterministic trap points across `wasmi`, `wasmtime`, and `w2c2`.
//!
//! Around every non-import `call` and `call_indirect`, instrumentation enforces the shared
//! call-depth limit (`oxi_depth >= MAX_RECURSION_DEPTH - 1`, matching `wasmi`'s `CallStack` depth
//! limit `512`). When a function has multiple non-import calls or a call inside a loop, `oxi_depth`
//! and `oxi_depth + 1` are also cached in locals at function entry.

use crate::cost::{locals_entry_cost, op_cost, BULK_BYTES_PER_UNIT_SHIFT, COST_TABLE_VERSION};
use crate::{Diagnostic, E_LIMIT, I_INTERNAL};
use oxiscript_abi::exports::{BUDGET, DEPTH, MAX_RECURSION_DEPTH, UNLIMITED};
use std::borrow::Cow;
use std::collections::HashSet;
use wasm_encoder::reencode::{Reencode, RoundtripReencoder};
use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, CustomSection, ExportKind, ExportSection, Function,
    GlobalSection, GlobalType, Instruction, Module, RawSection, SectionId, ValType,
};
use wasmparser::{ExternalKind, FunctionBody, Operator, Parser, Payload, TypeRef};

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameKind {
    Func,
    Block,
    Loop,
    If,
}

#[derive(Clone, Copy)]
struct Frame {
    reachable: bool,
    kind: FrameKind,
    targeted: bool,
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

/// Subtract `cost` from the local budget `b_local` (4 Wasm instructions, no branches or globals).
/// If `unchecked_cost` reaches `32_768` without a check, also emits a check so `wasmi`'s 100k
/// backstop cannot fire before `oxi_budget` on huge synthetic acyclic bodies.
fn emit_sub(func: &mut Function, cx: Ctx, cost: u64, unchecked_cost: &mut u64) {
    if cost == 0 {
        return;
    }
    let c = i64::try_from(cost).unwrap_or(i64::MAX);
    func.instruction(&Instruction::LocalGet(cx.b_local));
    func.instruction(&Instruction::I64Const(c));
    func.instruction(&Instruction::I64Sub);
    func.instruction(&Instruction::LocalSet(cx.b_local));
    *unchecked_cost = unchecked_cost.saturating_add(cost);
    if *unchecked_cost >= 32_768 {
        emit_check(func, cx);
        *unchecked_cost = 0;
    }
}

/// Value written back into `b_local` by the cold `< 0` branch when `oxi_unlimited != 0`.
const UNLIMITED_REFILL: i64 = i64::MAX / 2;

/// Cold `< 0` trap or unlimited-mode budget refill (10 Wasm instructions).
fn emit_trap_or_refill(func: &mut Function, cx: Ctx) {
    func.instruction(&Instruction::GlobalGet(cx.unlimited));
    func.instruction(&Instruction::If(BlockType::Empty));
    func.instruction(&Instruction::I64Const(UNLIMITED_REFILL));
    func.instruction(&Instruction::LocalSet(cx.b_local));
    func.instruction(&Instruction::Else);
    func.instruction(&Instruction::I64Const(-1));
    func.instruction(&Instruction::GlobalSet(cx.budget));
    func.instruction(&Instruction::Unreachable);
    func.instruction(&Instruction::End);
}

/// Single signed `< 0` check with cold `unreachable` / unlimited refill path (14 Wasm instructions).
fn emit_check(func: &mut Function, cx: Ctx) {
    func.instruction(&Instruction::LocalGet(cx.b_local));
    func.instruction(&Instruction::I64Const(0));
    func.instruction(&Instruction::I64LtS);
    func.instruction(&Instruction::If(BlockType::Empty));
    emit_trap_or_refill(func, cx);
    func.instruction(&Instruction::End);
}

fn emit_sync(func: &mut Function, cx: Ctx) {
    func.instruction(&Instruction::LocalGet(cx.b_local));
    func.instruction(&Instruction::GlobalSet(cx.budget));
}

fn emit_reload(func: &mut Function, cx: Ctx) {
    func.instruction(&Instruction::GlobalGet(cx.budget));
    func.instruction(&Instruction::LocalSet(cx.b_local));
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

/// Subtract `scale(scratch)` from `b_local` and trap/refill if `< 0` (20 instructions).
fn emit_scaled_charge(func: &mut Function, cx: Ctx, shift: i64, shl: bool) {
    func.instruction(&Instruction::LocalGet(cx.b_local));
    func.instruction(&Instruction::LocalGet(cx.scratch));
    func.instruction(&Instruction::I64ExtendI32U);
    func.instruction(&Instruction::I64Const(shift));
    func.instruction(if shl { &Instruction::I64Shl } else { &Instruction::I64ShrU });
    func.instruction(&Instruction::I64Sub);
    func.instruction(&Instruction::LocalTee(cx.b_local));
    func.instruction(&Instruction::I64Const(0));
    func.instruction(&Instruction::I64LtS);
    func.instruction(&Instruction::If(BlockType::Empty));
    emit_trap_or_refill(func, cx);
    func.instruction(&Instruction::End);
}

/// Before `memory.copy`, `memory.fill` and `memory.init`, parks length in `scratch`, charges
/// `len >> 6` against `b_local` (trapping if `< 0`), and restores `len` ([`DYN_CHARGE_LEN`] = 14 ops).
fn emit_bulk_charge(func: &mut Function, cx: Ctx) {
    func.instruction(&Instruction::LocalSet(cx.scratch));
    emit_scaled_charge(func, cx, i64::from(BULK_BYTES_PER_UNIT_SHIFT), false);
    func.instruction(&Instruction::LocalGet(cx.scratch));
}

/// `memory.grow` is charged `pages << 10` only AFTER it succeeded ([`GROW_LEN`] = 21 ops).
fn emit_charged_grow(func: &mut Function, cx: Ctx, op: Operator<'_>) -> Result<(), Diagnostic> {
    func.instruction(&Instruction::LocalSet(cx.scratch));
    func.instruction(&Instruction::LocalGet(cx.scratch));
    emit_reencoded(func, op)?;
    func.instruction(&Instruction::LocalTee(cx.scratch + 1));
    func.instruction(&Instruction::I32Const(-1));
    func.instruction(&Instruction::I32Ne);
    func.instruction(&Instruction::If(BlockType::Empty));
    emit_scaled_charge(func, cx, i64::from(16 - BULK_BYTES_PER_UNIT_SHIFT), true);
    func.instruction(&Instruction::End);
    func.instruction(&Instruction::LocalGet(cx.scratch + 1));
    Ok(())
}

const SUB_LEN: usize = 4;
const CHECK_LEN: usize = 14;
const SYNC_LEN: usize = 2;
const RELOAD_LEN: usize = 2;
const DYN_CHARGE_LEN: usize = 22;
const GROW_LEN: usize = 29;
const CACHED_GUARD_POST_LEN: usize = 4;
const UNCACHED_GUARD_POST_LEN: usize = 6;

/// A free (uninstrumented) callee is at most this many operators: its exact cost is folded into
/// the caller's linear segment, so the bound also keeps that cost far below the 32_768-unit interval.
const FREE_LEAF_MAX_OPS: usize = 128;

/// How a direct call to a defined function is metered (T7, "cheaper native fuel").
///
/// * `Normal`: the full guard with the `oxi_depth + 1` store, the call, the restore.
/// * `Leaf`: the callee makes no call, has no loop and no bulk/grow operation, so nothing below it
///   reads `oxi_depth`: the call keeps the depth/budget guard and the budget sync/reload but not the
///   two depth stores.
/// * `Free(cost)`: a branch-free leaf. Its body stays uninstrumented, its exact cost (`cost`, the same
///   units its instrumented body would have charged) is added to the caller's linear segment, and
///   the call needs neither depth stores nor a budget sync/reload.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallClass {
    Normal,
    Leaf,
    Free(u64),
}

fn is_leaf_op_free(op: &Operator<'_>) -> bool {
    !matches!(
        op,
        Operator::Call { .. }
            | Operator::CallIndirect { .. }
            | Operator::ReturnCall { .. }
            | Operator::ReturnCallIndirect { .. }
            | Operator::Loop { .. }
            | Operator::MemoryCopy { .. }
            | Operator::MemoryFill { .. }
            | Operator::MemoryInit { .. }
            | Operator::MemoryGrow { .. }
    )
}

/// Straight-line operators only: no control flow, no `global.set` (which gets an entry check).
fn is_straight_line_op(op: &Operator<'_>) -> bool {
    !matches!(
        op,
        Operator::Block { .. }
            | Operator::If { .. }
            | Operator::Else
            | Operator::Br { .. }
            | Operator::BrIf { .. }
            | Operator::BrTable { .. }
            | Operator::Return
            | Operator::Unreachable
            | Operator::GlobalSet { .. }
    )
}

/// Classify one plain (uninstrumented) body for its direct callers.
fn classify_ops(ops: &[Operator<'_>], declared: u64, address_taken: bool) -> CallClass {
    if !ops.iter().all(is_leaf_op_free) {
        return CallClass::Normal;
    }
    if address_taken || ops.len() > FREE_LEAF_MAX_OPS || !ops.iter().all(|o| is_straight_line_op(o) || matches!(o, Operator::End)) {
        return CallClass::Leaf;
    }
    // Only the final `end` may be a structural operator.
    if ops.iter().filter(|o| matches!(o, Operator::End)).count() != 1 {
        return CallClass::Leaf;
    }
    CallClass::Free(locals_entry_cost(declared) + ops.iter().map(op_cost).sum::<u64>())
}

/// Per-function instrumentation context.
#[derive(Clone, Copy)]
struct Ctx {
    budget: u32,
    depth: u32,
    unlimited: u32,
    imported_funcs: u32,
    b_local: u32,
    use_depth_local: bool,
    d_local: u32,
    d1_local: u32,
    scratch: u32,
}

fn is_depth_checked_call(op: &Operator<'_>, imported_funcs: u32) -> bool {
    match op {
        Operator::Call { function_index } => *function_index >= imported_funcs,
        Operator::CallIndirect { .. } => true,
        _ => false,
    }
}

/// Cache `oxi_depth` in locals when the function has >= 2 non-import calls or any non-import call
/// inside a loop. Single non-import calls outside loops (e.g. cold `oxi_trap` in leaf helpers)
/// read `oxi_depth` directly at the call site so the hot path touches zero depth globals.
fn should_cache_depth(ops: &[Operator<'_>], imported_funcs: u32) -> bool {
    let mut loop_depth = 0u32;
    let mut kinds: Vec<FrameKind> = Vec::new();
    let mut call_count = 0u32;
    for op in ops {
        match op {
            Operator::Loop { .. } => {
                loop_depth += 1;
                kinds.push(FrameKind::Loop);
            }
            Operator::Block { .. } => kinds.push(FrameKind::Block),
            Operator::If { .. } => kinds.push(FrameKind::If),
            Operator::End => {
                if kinds.pop() == Some(FrameKind::Loop) {
                    loop_depth = loop_depth.saturating_sub(1);
                }
            }
            _ if is_depth_checked_call(op, imported_funcs) => {
                call_count += 1;
                if loop_depth > 0 || call_count >= 2 {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn emit_depth_guard_and_call(
    func: &mut Function,
    cx: Ctx,
    op: Operator<'_>,
    class: CallClass,
) -> Result<(), Diagnostic> {
    let max_nested = i32::try_from(MAX_RECURSION_DEPTH.saturating_sub(1)).unwrap_or(i32::MAX);
    let emit_depth_ge = |func: &mut Function| {
        if cx.use_depth_local {
            func.instruction(&Instruction::LocalGet(cx.d_local));
        } else {
            func.instruction(&Instruction::GlobalGet(cx.depth));
        }
        func.instruction(&Instruction::I32Const(max_nested));
        func.instruction(&Instruction::I32GeU);
    };
    // BA-2b2r2-10: one combined register branch `(depth >= 511) | (b < 0)` bounds loop-free
    // call-chain overrun to a single linear segment per exhausted call. On the cold path, check
    // fuel first (`OXS-E0420` or unlimited refill), then trap `OXS-E0421` only if `depth >= 511`.
    emit_depth_ge(func);
    func.instruction(&Instruction::LocalGet(cx.b_local));
    func.instruction(&Instruction::I64Const(0));
    func.instruction(&Instruction::I64LtS);
    func.instruction(&Instruction::I32Or);
    func.instruction(&Instruction::If(BlockType::Empty));
    emit_check(func, cx);
    emit_depth_ge(func);
    func.instruction(&Instruction::If(BlockType::Empty));
    func.instruction(&Instruction::I32Const(-1));
    func.instruction(&Instruction::GlobalSet(cx.depth));
    func.instruction(&Instruction::Unreachable);
    func.instruction(&Instruction::End);
    func.instruction(&Instruction::End);

    match class {
        CallClass::Free(_) => {
            // The callee is uninstrumented, makes no call and never reads the budget or the depth.
            emit_reencoded(func, op)?;
            return Ok(());
        }
        CallClass::Leaf => {
            // Nothing below a leaf reads `oxi_depth`: only the budget travels through the global.
            emit_sync(func, cx);
            emit_reencoded(func, op)?;
            emit_reload(func, cx);
            return Ok(());
        }
        CallClass::Normal => {}
    }

    emit_sync(func, cx);
    if cx.use_depth_local {
        func.instruction(&Instruction::LocalGet(cx.d1_local));
    } else {
        func.instruction(&Instruction::GlobalGet(cx.depth));
        func.instruction(&Instruction::I32Const(1));
        func.instruction(&Instruction::I32Add);
    }
    func.instruction(&Instruction::GlobalSet(cx.depth));

    emit_reencoded(func, op)?;

    if cx.use_depth_local {
        func.instruction(&Instruction::LocalGet(cx.d_local));
    } else {
        func.instruction(&Instruction::GlobalGet(cx.depth));
        func.instruction(&Instruction::I32Const(1));
        func.instruction(&Instruction::I32Sub);
    }
    func.instruction(&Instruction::GlobalSet(cx.depth));
    emit_reload(func, cx);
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

fn mark_target(frames: &mut [Frame], depth: u32) {
    if let Some(idx) = frames.len().checked_sub(1 + depth as usize) {
        frames[idx].targeted = true;
    }
}

fn instrument_body(
    body: &FunctionBody<'_>,
    budget_global: u32,
    depth_global: u32,
    unlimited_global: u32,
    imported_funcs: u32,
    n_params: u32,
    classes: &[CallClass],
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
    let use_depth_local = should_cache_depth(&ops, imported_funcs);
    let has_bulk = ops.iter().any(is_bulk);
    if has_bulk {
        declared += 2;
    }
    let base_local = u32::try_from(u64::from(n_params) + locals.iter().map(|(c, _)| u64::from(*c)).sum::<u64>())
        .map_err(|_| err("meter: too many locals"))?;
    let b_local = base_local;
    locals.push((1, ValType::I64));
    let mut next_local = base_local + 1;
    let (d_local, d1_local) = if use_depth_local {
        let d = next_local;
        locals.push((2, ValType::I32));
        next_local += 2;
        (d, d + 1)
    } else {
        (0, 0)
    };
    let scratch = if has_bulk {
        let s = next_local;
        locals.push((2, ValType::I32));
        s
    } else {
        0
    };

    let cx = Ctx {
        budget: budget_global,
        depth: depth_global,
        unlimited: unlimited_global,
        imported_funcs,
        b_local,
        use_depth_local,
        d_local,
        d1_local,
        scratch,
    };

    // Zeroing the declared locals is work every engine does on entry (BA-2b2-04): charged once,
    // folded into the function's first linear segment.
    let mut pending_cost = locals_entry_cost(declared);
    let mut unchecked_cost: u64 = 0;
    let mut checked_entry = false;
    let mut func = Function::new(locals);

    // Function prologue: load `oxi_budget` (and `oxi_depth` if cached) into locals.
    emit_reload(&mut func, cx);
    if use_depth_local {
        func.instruction(&Instruction::GlobalGet(depth_global));
        func.instruction(&Instruction::LocalTee(d_local));
        func.instruction(&Instruction::I32Const(1));
        func.instruction(&Instruction::I32Add);
        func.instruction(&Instruction::LocalSet(d1_local));
    }

    let mut frames = vec![Frame {
        reachable: true,
        kind: FrameKind::Func,
        targeted: false,
    }];

    for op in ops {
        if frames.is_empty() {
            return Err(err("meter: operator after the end of the function body"));
        }
        let top_reachable = frames.last().is_some_and(|f| f.reachable);
        match &op {
            Operator::Block { .. } => {
                emit_reencoded(&mut func, op)?;
                frames.push(Frame {
                    reachable: top_reachable,
                    kind: FrameKind::Block,
                    targeted: false,
                });
            }
            Operator::Loop { .. } => {
                if top_reachable {
                    emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
                }
                emit_reencoded(&mut func, op)?;
                if top_reachable {
                    emit_check(&mut func, cx);
                    unchecked_cost = 0;
                    checked_entry = true;
                }
                frames.push(Frame {
                    reachable: top_reachable,
                    kind: FrameKind::Loop,
                    targeted: false,
                });
            }
            Operator::If { .. } => {
                if top_reachable {
                    pending_cost = pending_cost.saturating_add(op_cost(&op));
                    emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
                }
                emit_reencoded(&mut func, op)?;
                frames.push(Frame {
                    reachable: top_reachable,
                    kind: FrameKind::If,
                    targeted: false,
                });
            }
            Operator::Else => {
                if top_reachable {
                    emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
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
                let frame = frames.pop().expect("checked non-empty");
                let is_func_end = frames.is_empty();
                if top_reachable {
                    if is_func_end {
                        emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
                        emit_check(&mut func, cx);
                        emit_sync(&mut func, cx);
                        unchecked_cost = 0;
                    } else if frame.kind != FrameKind::Block || frame.targeted {
                        emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
                    }
                }
                emit_reencoded(&mut func, op)?;
            }
            Operator::Br { relative_depth } => {
                if top_reachable {
                    mark_target(&mut frames, *relative_depth);
                    pending_cost = pending_cost.saturating_add(op_cost(&op));
                    emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
                    if let Some(top) = frames.last_mut() {
                        top.reachable = false;
                    }
                }
                emit_reencoded(&mut func, op)?;
            }
            Operator::BrTable { targets } => {
                if top_reachable {
                    let default = targets.default();
                    let list: Vec<u32> = targets.targets().collect::<Result<Vec<_>, _>>()
                        .map_err(|e| err(format!("meter: bad br_table: {e}")))?;
                    for d in list {
                        mark_target(&mut frames, d);
                    }
                    mark_target(&mut frames, default);
                    pending_cost = pending_cost.saturating_add(op_cost(&op));
                    emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
                    if let Some(top) = frames.last_mut() {
                        top.reachable = false;
                    }
                }
                emit_reencoded(&mut func, op)?;
            }
            Operator::BrIf { relative_depth } => {
                if top_reachable {
                    mark_target(&mut frames, *relative_depth);
                    pending_cost = pending_cost.saturating_add(op_cost(&op));
                    emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
                }
                emit_reencoded(&mut func, op)?;
            }
            Operator::Return | Operator::ReturnCall { .. } | Operator::ReturnCallIndirect { .. } => {
                if top_reachable {
                    pending_cost = pending_cost.saturating_add(op_cost(&op));
                    emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
                    emit_check(&mut func, cx);
                    emit_sync(&mut func, cx);
                    unchecked_cost = 0;
                    if let Some(top) = frames.last_mut() {
                        top.reachable = false;
                    }
                }
                emit_reencoded(&mut func, op)?;
            }
            Operator::Unreachable => {
                if top_reachable {
                    pending_cost = pending_cost.saturating_add(op_cost(&op));
                    emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
                    emit_check(&mut func, cx);
                    emit_sync(&mut func, cx);
                    unchecked_cost = 0;
                    if let Some(top) = frames.last_mut() {
                        top.reachable = false;
                    }
                }
                emit_reencoded(&mut func, op)?;
            }
            Operator::Call { .. } | Operator::CallIndirect { .. } => {
                if top_reachable {
                    let class = match &op {
                        Operator::Call { function_index } if *function_index >= cx.imported_funcs => classes
                            .get((*function_index - cx.imported_funcs) as usize)
                            .copied()
                            .unwrap_or(CallClass::Normal),
                        _ => CallClass::Normal,
                    };
                    pending_cost = pending_cost.saturating_add(op_cost(&op));
                    if let CallClass::Free(c) = class {
                        pending_cost = pending_cost.saturating_add(c);
                    }
                    emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
                    if is_depth_checked_call(&op, cx.imported_funcs) {
                        emit_depth_guard_and_call(&mut func, cx, op, class)?;
                        unchecked_cost = 0;
                    } else {
                        emit_sync(&mut func, cx);
                        emit_reencoded(&mut func, op)?;
                        emit_reload(&mut func, cx);
                    }
                } else {
                    emit_reencoded(&mut func, op)?;
                }
            }
            Operator::MemoryGrow { .. } => {
                if top_reachable {
                    pending_cost = pending_cost.saturating_add(op_cost(&op));
                    emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
                    emit_check(&mut func, cx);
                    unchecked_cost = 0;
                    checked_entry = true;
                    emit_charged_grow(&mut func, cx, op)?;
                } else {
                    emit_reencoded(&mut func, op)?;
                }
            }
            Operator::MemoryCopy { .. } | Operator::MemoryFill { .. } | Operator::MemoryInit { .. } => {
                if top_reachable {
                    pending_cost = pending_cost.saturating_add(op_cost(&op));
                    emit_bulk_charge(&mut func, cx);
                }
                emit_reencoded(&mut func, op)?;
            }
            Operator::GlobalSet { .. } => {
                if top_reachable && !checked_entry {
                    emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
                    emit_check(&mut func, cx);
                    unchecked_cost = 0;
                    checked_entry = true;
                }
                if top_reachable {
                    pending_cost = pending_cost.saturating_add(op_cost(&op));
                }
                emit_reencoded(&mut func, op)?;
            }
            _ => {
                if top_reachable {
                    pending_cost = pending_cost.saturating_add(op_cost(&op));
                }
                emit_reencoded(&mut func, op)?;
            }
        }
    }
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
    /// Function indices that can be entered other than by a plain direct `call`: exported, in an
    /// element segment, the start function, a `ref.func` operand or a `return_call` target.
    address_taken: HashSet<u32>,
}

fn collect_ref_funcs(expr: &wasmparser::ConstExpr<'_>, out: &mut HashSet<u32>) {
    for op in expr.get_operators_reader() {
        if let Ok(Operator::RefFunc { function_index }) = op {
            out.insert(function_index);
        }
    }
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
        address_taken: HashSet::new(),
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
                    collect_ref_funcs(&g.init_expr, &mut p.address_taken);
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
                    if kind == ExportKind::Func {
                        p.address_taken.insert(e.index);
                    }
                    p.exports.push((e.name.to_string(), kind, e.index));
                }
                p.order.push(Piece::ExportSlot);
            }
            Payload::TableSection(r) => {
                let range = r.range();
                for t in r {
                    let t = t.map_err(|e| err(format!("meter: bad table: {e}")))?;
                    if let wasmparser::TableInit::Expr(e) = &t.init {
                        collect_ref_funcs(e, &mut p.address_taken);
                    }
                }
                p.order.push(Piece::Raw {
                    id: SectionId::Table as u8,
                    data: &wasm[range.start as usize..range.end as usize],
                });
            }
            Payload::StartSection { func, range } => {
                p.address_taken.insert(func);
                p.order.push(Piece::Raw {
                    id: SectionId::Start as u8,
                    data: &wasm[range.start as usize..range.end as usize],
                });
            }
            Payload::ElementSection(r) => {
                let range = r.range();
                for el in r.clone() {
                    let el = el.map_err(|e| err(format!("meter: bad element: {e}")))?;
                    match el.items {
                        wasmparser::ElementItems::Functions(fs) => {
                            for f in fs {
                                p.address_taken.insert(f.map_err(|e| err(format!("meter: bad element: {e}")))?);
                            }
                        }
                        wasmparser::ElementItems::Expressions(_, exprs) => {
                            for e in exprs {
                                collect_ref_funcs(&e.map_err(|e| err(format!("meter: bad element: {e}")))?, &mut p.address_taken);
                            }
                        }
                    }
                }
                p.order.push(Piece::Raw {
                    id: SectionId::Element as u8,
                    data: &wasm[range.start as usize..range.end as usize],
                });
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
                // `strip` of a module that had no globals of its own must not invent an empty section
                // (an instrumented module always has the three meter globals, so never empty there).
                if !gs.is_empty() {
                    out.section(gs);
                }
                emitted_global = true;
            }
            Piece::ExportSlot => {
                if !p.saw_global && !emitted_global {
                    out.section(gs);
                    emitted_global = true;
                }
                if !es.is_empty() {
                    out.section(es);
                }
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

/// Read the locals and operators of one body.
fn read_body<'a>(body: &FunctionBody<'a>) -> Result<(Vec<(u32, ValType)>, Vec<Operator<'a>>), String> {
    let mut locals = Vec::new();
    for entry in body.get_locals_reader().map_err(|e| e.to_string())? {
        let (count, ty) = entry.map_err(|e| e.to_string())?;
        locals.push((count, conv_val_type(ty).map_err(|e| e.message)?));
    }
    let mut rd = body.get_operators_reader().map_err(|e| e.to_string())?;
    let mut ops = Vec::new();
    while !rd.eof() {
        ops.push(rd.read().map_err(|e| e.to_string())?);
    }
    Ok((locals, ops))
}

/// A body unchanged (re-encoded the same way the meter re-encodes everything it copies).
fn copy_body(body: &FunctionBody<'_>) -> Result<Function, String> {
    let (locals, ops) = read_body(body)?;
    let mut f = Function::new(locals);
    for op in ops {
        emit_reencoded(&mut f, op).map_err(|e| e.message)?;
    }
    Ok(f)
}

/// The [`CallClass`] of every defined function of a plain module.
fn classify_module(p: &Parsed<'_>) -> Result<Vec<CallClass>, Diagnostic> {
    let mut taken = p.address_taken.clone();
    let mut shapes = Vec::with_capacity(p.bodies.len());
    for body in &p.bodies {
        let (locals, ops) = read_body(body).map_err(err)?;
        for op in &ops {
            match op {
                Operator::RefFunc { function_index } | Operator::ReturnCall { function_index } => {
                    taken.insert(*function_index);
                }
                _ => {}
            }
        }
        let declared: u64 = locals.iter().map(|(c, _)| u64::from(*c)).sum();
        shapes.push((ops, declared));
    }
    Ok(shapes
        .iter()
        .enumerate()
        .map(|(k, (ops, declared))| {
            let idx = p.imported_funcs + k as u32;
            classify_ops(ops, *declared, taken.contains(&idx))
        })
        .collect())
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
    if p.exports.iter().any(|(n, _, _)| n == BUDGET || n == DEPTH || n == UNLIMITED) {
        return Err(err(format!("meter: module already exports `{BUDGET}`, `{DEPTH}`, or `{UNLIMITED}`")));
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

    let unlimited_global = p.imported_globals + globals.len() as u32;
    globals.push((
        GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        },
        ConstExpr::i32_const(0),
    ));
    exports.push((UNLIMITED.to_string(), ExportKind::Global, unlimited_global));

    let mut gs = GlobalSection::new();
    for (ty, expr) in &globals {
        gs.global(*ty, expr);
    }
    let mut es = ExportSection::new();
    for (name, kind, idx) in &exports {
        es.export(name, *kind, *idx);
    }
    let classes = classify_module(&p)?;
    let mut cs = CodeSection::new();
    for ((body, n_params), class) in p.bodies.iter().zip(&p.params).zip(&classes) {
        let f = if matches!(class, CallClass::Free(_)) {
            copy_body(body).map_err(err)?
        } else {
            instrument_body(body, budget_global, depth_global, unlimited_global, p.imported_funcs, *n_params, &classes)?
        };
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

/// Undo one call-site guard that starts at `ops[start]` (see [`emit_depth_guard_and_call`]): copies the
/// guarded call, skips the guard and whatever follows the call for its [`CallClass`], and returns the
/// index of the next operator. The guard holds no call, so the first call at or after `start` is the
/// guarded one.
fn strip_guarded_call(
    f: &mut Function,
    ops: &[Operator<'_>],
    start: usize,
    b: u32,
    d: u32,
    d_local: Option<u64>,
) -> Result<usize, String> {
    let rel = ops[start..]
        .iter()
        .position(|o| matches!(o, Operator::Call { .. } | Operator::CallIndirect { .. }))
        .ok_or("truncated depth guard")?;
    let call = start + rel;
    emit_reencoded(f, ops[call].clone()).map_err(|e| e.message)?;
    let after = call + 1;
    Ok(match ops.get(after) {
        // Normal: depth restore (the original module cannot refer to the depth global or the meter's locals).
        Some(Operator::GlobalGet { global_index }) if *global_index == d => after + UNCACHED_GUARD_POST_LEN,
        Some(Operator::LocalGet { local_index }) if Some(u64::from(*local_index)) == d_local => after + CACHED_GUARD_POST_LEN,
        // Leaf: only the budget reload follows (the generic arm skips it); Free: nothing follows.
        Some(Operator::GlobalGet { global_index }) if *global_index == b => after + RELOAD_LEN,
        _ => after,
    })
}

/// Undo [`instrument_body`] on one body of an instrumented module: drop the meter's locals and
/// every charge / check / sync / depth-guard sequence. Loose on purpose (it skips fixed instruction
/// counts): [`verify`] only accepts a module when re-instrumenting the result gives the same bytes.
fn strip_body(
    body: &FunctionBody<'_>,
    b: u32,
    d: u32,
    imported_funcs: u32,
    n_params: u32,
) -> Result<Function, String> {
    let (mut locals, ops) = read_body(body)?;
    // An instrumented body always starts by loading the budget. A body that does not is a branch-free
    // leaf the meter left alone ([`CallClass::Free`]); `verify` re-instruments and compares bytes, so a
    // body that only looks like one is refused there.
    if !matches!(ops.first(), Some(Operator::GlobalGet { global_index }) if *global_index == b) {
        let mut f = Function::new(locals);
        for op in ops {
            emit_reencoded(&mut f, op).map_err(|e| e.message)?;
        }
        return Ok(f);
    }
    let has_bulk = ops.iter().any(is_bulk);
    if has_bulk {
        match locals.pop() {
            Some((2, ValType::I32)) => {}
            _ => return Err("bulk operation without the meter's scratch locals".into()),
        }
    }
    let use_depth_local = should_cache_depth(&ops, imported_funcs);
    if use_depth_local {
        match locals.pop() {
            Some((2, ValType::I32)) => {}
            _ => return Err("missing meter depth locals".into()),
        }
    }
    match locals.pop() {
        Some((1, ValType::I64)) => {}
        _ => return Err("missing meter budget local".into()),
    }
    let declared: u64 = locals.iter().map(|(c, _)| u64::from(*c)).sum();
    let b_local = u64::from(n_params) + declared;
    let d_local = b_local + 1;
    let scratch = if use_depth_local { b_local + 3 } else { b_local + 1 };

    let mut f = Function::new(locals);
    let mut i = 0;
    while i < ops.len() {
        match &ops[i] {
            Operator::GlobalGet { global_index } if *global_index == b => {
                i += RELOAD_LEN;
            }
            Operator::GlobalGet { global_index } if *global_index == d => {
                if use_depth_local
                    && matches!(ops.get(i + 1), Some(Operator::LocalTee { local_index }) if u64::from(*local_index) == d_local)
                {
                    i += 5;
                } else {
                    i = strip_guarded_call(&mut f, &ops, i, b, d, use_depth_local.then_some(d_local))?;
                }
            }
            Operator::LocalGet { local_index } if u64::from(*local_index) == b_local => {
                if matches!(ops.get(i + 1), Some(Operator::GlobalSet { global_index }) if *global_index == b) {
                    i += SYNC_LEN;
                } else if matches!(ops.get(i + 2), Some(Operator::I64LtS)) {
                    i += CHECK_LEN;
                } else if matches!(ops.get(i + 2), Some(Operator::I64Sub)) {
                    i += SUB_LEN;
                } else {
                    return Err("unexpected reference to meter budget local".into());
                }
            }
            Operator::LocalGet { local_index } if use_depth_local && u64::from(*local_index) == d_local => {
                i = strip_guarded_call(&mut f, &ops, i, b, d, Some(d_local))?;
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

/// Strip the meter's instrumentation from `wasm` (removing added globals, exports, locals, and
/// inline sequences) without re-instrumenting. Used by [`verify`] and static size probes.
pub fn strip(wasm: &[u8]) -> Result<Vec<u8>, String> {
    let p = parse(wasm).map_err(|e| e.message)?;
    let n = p.exports.len();
    let ng = p.imported_globals + p.globals.len() as u32;
    if n < 3 || p.globals.len() < 3 {
        return Err(format!("module has no `{BUDGET}`/`{DEPTH}`/`{UNLIMITED}` counters (not instrumented by the compiler's meter)"));
    }
    let (b, d, u) = (ng - 3, ng - 2, ng - 1);
    let ok_exports = matches!(&p.exports[n - 3], (name, ExportKind::Global, i) if name == BUDGET && *i == b)
        && matches!(&p.exports[n - 2], (name, ExportKind::Global, i) if name == DEPTH && *i == d)
        && matches!(&p.exports[n - 1], (name, ExportKind::Global, i) if name == UNLIMITED && *i == u);
    if !ok_exports {
        return Err(format!("`{BUDGET}`/`{DEPTH}`/`{UNLIMITED}` are not the meter's trailing global exports"));
    }
    let mut gs = GlobalSection::new();
    for (ty, expr) in &p.globals[..p.globals.len() - 3] {
        gs.global(*ty, expr);
    }
    let mut es = ExportSection::new();
    for (name, kind, idx) in &p.exports[..n - 3] {
        es.export(name, *kind, *idx);
    }
    let mut cs = CodeSection::new();
    for (body, n_params) in p.bodies.iter().zip(&p.params) {
        cs.function(&strip_body(body, b, d, p.imported_funcs, *n_params)?);
    }
    Ok(assemble(&p, &gs, &es, &cs))
}

/// How [`instrument`] would meter a call to each defined function of the plain module `wasm`, and the
/// number of imported functions (measurement tooling for the stage notes, not part of the ABI).
#[doc(hidden)]
pub fn call_classes(wasm: &[u8]) -> Result<(u32, Vec<CallClass>), String> {
    let p = parse(wasm).map_err(|e| e.message)?;
    let classes = classify_module(&p).map_err(|e| e.message)?;
    Ok((p.imported_funcs, classes))
}

/// Measurement tooling: the plain module `wasm` with a mutable `i64` global `oxi_cnt_<k>` per defined function
/// `k` (exported), incremented on every entry. Run it to count dynamic calls per callee.
#[doc(hidden)]
pub fn entry_counters(wasm: &[u8]) -> Result<Vec<u8>, String> {
    let p = parse(wasm).map_err(|e| e.message)?;
    let base = p.imported_globals + p.globals.len() as u32;
    let mut gs = GlobalSection::new();
    for (ty, expr) in &p.globals {
        gs.global(*ty, expr);
    }
    let mut es = ExportSection::new();
    for (name, kind, idx) in &p.exports {
        es.export(name, *kind, *idx);
    }
    let mut cs = CodeSection::new();
    for (k, body) in p.bodies.iter().enumerate() {
        let c = base + k as u32;
        gs.global(GlobalType { val_type: ValType::I64, mutable: true, shared: false }, &ConstExpr::i64_const(0));
        es.export(&format!("oxi_cnt_{k}"), ExportKind::Global, c);
        let (locals, ops) = read_body(body)?;
        let mut f = Function::new(locals);
        f.instruction(&Instruction::GlobalGet(c));
        f.instruction(&Instruction::I64Const(1));
        f.instruction(&Instruction::I64Add);
        f.instruction(&Instruction::GlobalSet(c));
        for op in ops {
            emit_reencoded(&mut f, op).map_err(|e| e.message)?;
        }
        cs.function(&f);
    }
    Ok(assemble(&p, &gs, &es, &cs))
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
    let stripped = strip(wasm)?;
    crate::validate_for(&stripped, oxiscript_abi::target::Target::Server)
        .map_err(|e| format!("module without its counters is not valid Wasm: {e}"))?;
    let again = instrument(&stripped).map_err(|e| e.message)?;
    if again != wasm {
        return Err("module's fuel/depth instrumentation differs from the meter's (tampered or foreign)".into());
    }
    Ok(())
}
