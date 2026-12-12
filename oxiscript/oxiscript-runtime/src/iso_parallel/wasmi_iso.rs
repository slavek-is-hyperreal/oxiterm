//! A wasmi-backed isolate: its own `Store` (own memory, own fuel), a poll-style guest.
//!
//! Guest ABI (a tiny stand-in for the state-machine lowering of async-spec section 7):
//! imports from module `iso`: `send(ch, ptr, len) -> i32` (0 sent, 1 full, 2 closed),
//! `recv(ch, ptr, cap) -> i32` (length, -1 empty, -2 end of stream; a message longer than
//! `cap` traps), `close(ch)`; exports `memory` and `step() -> i32`: -1 = parked (the host
//! recorded what it waits for from the failed `send`/`recv`), `n >= 0` = done with result
//! `n` (4 bytes little endian). A turn that only polls a still-blocked channel costs engine
//! fuel in this adapter, so per-isolate fuel of wasmi isolates may differ between schedules
//! by the polling work (AS-63); the tests therefore do not compare it.
//!
//! A `Store<T>` is `Send` when `T` is, so the executor moves the whole isolate between
//! worker threads at turn boundaries; `#![forbid(unsafe_code)]` stays intact.
use wasmi::{Caller, Config, Engine, Linker, Memory, Module, Store, TypedFunc};

use super::{Ctx, Isolate, RecvOutcome, SendOutcome, Step};

struct HostData {
    cx: Ctx,
}

pub struct WasmiIsolate {
    store: Store<HostData>,
    step: TypedFunc<(), i32>,
    slice: u64,
}

fn mem(caller: &Caller<'_, HostData>) -> Result<Memory, wasmi::Error> {
    caller.get_export("memory").and_then(wasmi::Extern::into_memory).ok_or_else(|| wasmi::Error::new("no exported memory"))
}

impl WasmiIsolate {
    /// `slice`: engine fuel granted for one turn.
    pub fn new(wasm: &[u8], slice: u64) -> Result<Self, String> {
        let mut c = Config::default();
        c.consume_fuel(true);
        let engine = Engine::new(&c);
        let module = Module::new(&engine, wasm).map_err(|e| e.to_string())?;
        let mut store = Store::new(&engine, HostData { cx: Ctx::detached() });
        store.set_fuel(slice).map_err(|e| e.to_string())?;
        let mut linker = <Linker<HostData>>::new(&engine);
        linker
            .func_wrap("iso", "send", |mut caller: Caller<'_, HostData>, ch: i32, ptr: i32, len: i32| -> Result<i32, wasmi::Error> {
                let m = mem(&caller)?;
                let mut buf = vec![0u8; len as u32 as usize];
                m.read(&caller, ptr as u32 as usize, &mut buf).map_err(|e| wasmi::Error::new(e.to_string()))?;
                Ok(match caller.data_mut().cx.send(ch as usize, buf) {
                    SendOutcome::Sent => 0,
                    SendOutcome::Full(_) => 1,
                    SendOutcome::Closed(_) => 2,
                })
            })
            .map_err(|e| e.to_string())?;
        linker
            .func_wrap("iso", "recv", |mut caller: Caller<'_, HostData>, ch: i32, ptr: i32, cap: i32| -> Result<i32, wasmi::Error> {
                let m = mem(&caller)?;
                match caller.data_mut().cx.recv(ch as usize) {
                    RecvOutcome::Msg(b) => {
                        if b.len() > cap as u32 as usize {
                            return Err(wasmi::Error::new("message larger than the receive buffer"));
                        }
                        m.write(&mut caller, ptr as u32 as usize, &b).map_err(|e| wasmi::Error::new(e.to_string()))?;
                        Ok(b.len() as i32)
                    }
                    RecvOutcome::Empty => Ok(-1),
                    RecvOutcome::End => Ok(-2),
                }
            })
            .map_err(|e| e.to_string())?;
        linker
            .func_wrap("iso", "close", |mut caller: Caller<'_, HostData>, ch: i32| {
                caller.data_mut().cx.close(ch as usize);
            })
            .map_err(|e| e.to_string())?;
        let inst = linker.instantiate_and_start(&mut store, &module).map_err(|e| e.to_string())?;
        let step = inst.get_typed_func::<(), i32>(&store, "step").map_err(|e| e.to_string())?;
        Ok(WasmiIsolate { store, step, slice })
    }
}

impl Isolate for WasmiIsolate {
    fn step(&mut self, cx: &mut Ctx) -> Step {
        std::mem::swap(&mut self.store.data_mut().cx, cx);
        let _ = self.store.set_fuel(self.slice);
        let r = self.step.call(&mut self.store, ());
        let used = self.slice - self.store.get_fuel().unwrap_or(0);
        std::mem::swap(&mut self.store.data_mut().cx, cx);
        let charged = cx.charge(used);
        match r {
            Err(e) if e.as_trap_code() == Some(wasmi::TrapCode::OutOfFuel) => Step::OutOfFuel,
            Err(e) => Step::Trap(e.to_string()),
            Ok(_) if charged.is_err() => Step::OutOfFuel,
            Ok(-1) => Step::Park,
            Ok(n) => Step::Done(n.to_le_bytes().to_vec()),
        }
    }
}
