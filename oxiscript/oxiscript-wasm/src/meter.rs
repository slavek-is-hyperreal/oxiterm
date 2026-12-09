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
const CACHED_GUARD_PRE_LEN: usize = 35;
const CACHED_GUARD_POST_LEN: usize = 4;
const UNCACHED_GUARD_PRE_LEN: usize = 37;
const UNCACHED_GUARD_POST_LEN: usize = 6;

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
                    pending_cost = pending_cost.saturating_add(op_cost(&op));
                    emit_sub(&mut func, cx, std::mem::take(&mut pending_cost), &mut unchecked_cost);
                    if is_depth_checked_call(&op, cx.imported_funcs) {
                        emit_depth_guard_and_call(&mut func, cx, op)?;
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
    let mut cs = CodeSection::new();
    for (body, n_params) in p.bodies.iter().zip(&p.params) {
        let f = instrument_body(body, budget_global, depth_global, unlimited_global, p.imported_funcs, *n_params)?;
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
                    let call = ops
                        .get(i + UNCACHED_GUARD_PRE_LEN)
                        .ok_or("truncated uncached depth guard")?
                        .clone();
                    emit_reencoded(&mut f, call).map_err(|e| e.message.clone())?;
                    i += UNCACHED_GUARD_PRE_LEN + 1 + UNCACHED_GUARD_POST_LEN;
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
                let call = ops
                    .get(i + CACHED_GUARD_PRE_LEN)
                    .ok_or("truncated cached depth guard")?
                    .clone();
                emit_reencoded(&mut f, call).map_err(|e| e.message.clone())?;
                i += CACHED_GUARD_PRE_LEN + 1 + CACHED_GUARD_POST_LEN;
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
