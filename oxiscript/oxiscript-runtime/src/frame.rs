//! Frame size of a function in values (BA-2b2r2-08): `params + results + declared locals + the deepest operand stack`.
//!
//! The number is a conservative bound of what one live call of the function costs on every engine: the cells of
//! wasmi's value stack and (times a safety factor, see `oxiscript-native`'s driver) the bytes of the C stack of a
//! native build. The loader refuses a module with a function above [`oxiscript_abi::exports::MAX_FRAME_VALUES`]
//! (`OXS-E0434`), and the engine's value stack is sized for [`oxiscript_abi::exports::MAX_RECURSION_DEPTH`] frames of
//! that size, so the 512-frame depth bound (`OXS-E0421`) is the only stack limit any engine ever reaches.

use wasmparser::{CompositeInnerType, FunctionBody, Parser, Payload, Validator, WasmFeatures};

/// The frame size, in values, of each defined function (code-section order), operand stack measured on the validator.
///
/// `Err` when the module does not validate (the engine refuses it with its own code).
pub fn frame_values(wasm: &[u8]) -> Result<Vec<u32>, String> {
    let mut v = Validator::new_with_features(WasmFeatures::all());
    let mut out = Vec::new();
    let mut allocs = wasmparser::FuncValidatorAllocations::default();
    // (params, results) of every type, and the type of every defined function
    let mut types: Vec<(u64, u64)> = Vec::new();
    let mut fn_types: Vec<u32> = Vec::new();
    for payload in Parser::new(0).parse_all(wasm) {
        let payload = payload.map_err(|e| e.to_string())?;
        match &payload {
            Payload::TypeSection(r) => {
                for rg in r.clone() {
                    for st in rg.map_err(|e| e.to_string())?.into_types() {
                        types.push(match st.composite_type.inner {
                            CompositeInnerType::Func(ft) => (ft.params().len() as u64, ft.results().len() as u64),
                            _ => (0, 0),
                        });
                    }
                }
            }
            Payload::FunctionSection(r) => {
                for t in r.clone() {
                    fn_types.push(t.map_err(|e| e.to_string())?);
                }
            }
            _ => {}
        }
        if let Payload::CodeSectionEntry(body) = &payload {
            let f = v.code_section_entry(body).map_err(|e| e.to_string())?;
            let mut fv = f.into_validator(allocs);
            let (params, results) = fn_types.get(out.len()).and_then(|t| types.get(*t as usize)).copied().ok_or("function without a type")?;
            let mut max_h = 0u32;
            let locals = declared_locals(body)?;
            fv.read_locals(&mut body.get_binary_reader()).map_err(|e| e.to_string())?;
            let mut rd = body.get_operators_reader().map_err(|e| e.to_string())?;
            while !rd.eof() {
                let off = rd.original_position();
                let op = rd.read().map_err(|e| e.to_string())?;
                fv.op(off, &op).map_err(|e| e.to_string())?;
                max_h = max_h.max(fv.operand_stack_height());
            }
            fv.finish(rd.original_position()).map_err(|e| e.to_string())?;
            allocs = fv.into_allocations();
            out.push(u32::try_from(params + results + locals + u64::from(max_h)).unwrap_or(u32::MAX));
        } else {
            v.payload(&payload).map_err(|e| e.to_string())?;
        }
    }
    Ok(out)
}

fn declared_locals(body: &FunctionBody<'_>) -> Result<u64, String> {
    let mut n = 0u64;
    for e in body.get_locals_reader().map_err(|e| e.to_string())? {
        n += u64::from(e.map_err(|e| e.to_string())?.0);
    }
    Ok(n)
}

/// The largest frame of the module, in values (0 for a module without code).
pub fn max_frame_values(wasm: &[u8]) -> Result<u32, String> {
    Ok(frame_values(wasm)?.into_iter().max().unwrap_or(0))
}
