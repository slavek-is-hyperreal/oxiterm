//! `host:clock@1`: wall clock and monotonic stopwatch.

use oxiscript_abi::idl::{self, IdlFn, Interface};
use oxiscript_runtime::capability::{Capability, CapabilityProvider, HostError, InstanceCtx, Value};
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// The stopwatch origin: one per process, so two instances (a reload) never see it go backwards.
static ORIGIN: OnceLock<Instant> = OnceLock::new();

/// Milliseconds since the Unix epoch (negative before 1970).
pub fn wall_millis() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_millis()).map_or(i64::MIN, |v| -v),
    }
}

/// Nanoseconds on the monotonic stopwatch (`Instant` never goes backwards).
pub fn monotonic_nanos() -> u64 {
    let origin = ORIGIN.get_or_init(Instant::now);
    u64::try_from(origin.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

pub struct ClockProvider {
    itf: Interface,
}

impl ClockProvider {
    pub fn new() -> ClockProvider {
        let itf = idl::parse(idl::CLOCK_IDL).expect("bundled clock.idl parses").remove(0);
        // Start the stopwatch now, so the first reading is small.
        let _ = monotonic_nanos();
        ClockProvider { itf }
    }
}

impl Default for ClockProvider {
    fn default() -> Self {
        ClockProvider::new()
    }
}

impl CapabilityProvider for ClockProvider {
    fn interface(&self) -> &Interface {
        &self.itf
    }

    fn instantiate(&self, _ctx: &InstanceCtx) -> Box<dyn Capability> {
        Box::new(ClockCap)
    }
}

struct ClockCap;

impl Capability for ClockCap {
    fn call(&mut self, func: &IdlFn, _args: &[Value]) -> Result<Option<Value>, HostError> {
        match func.name.as_str() {
            "now" => Ok(Some(Value::I64(wall_millis()))),
            // a u64 travels as the same 64 bits
            "monotonic" => Ok(Some(Value::I64(monotonic_nanos() as i64))),
            other => Err(HostError::Trap(format!("clock: unexpected call `{other}`"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monotonic_never_decreases() {
        let mut last = monotonic_nanos();
        for _ in 0..10_000 {
            let n = monotonic_nanos();
            assert!(n >= last, "the stopwatch went backwards: {last} then {n}");
            last = n;
        }
    }

    #[test]
    fn wall_clock_is_after_2024() {
        // 2024-01-01T00:00:00Z
        assert!(wall_millis() > 1_704_067_200_000, "the clock reads {}", wall_millis());
    }

    #[test]
    fn capability_answers_both_calls() {
        let p = ClockProvider::new();
        let mut c = p.instantiate(&InstanceCtx { namespace: "t".into(), seed: 0 });
        let itf = p.interface().clone();
        let f = |n: &str| itf.fns.iter().find(|f| f.name == n).unwrap().clone();
        assert!(matches!(c.call(&f("now"), &[]), Ok(Some(Value::I64(v))) if v > 0));
        let a = c.call(&f("monotonic"), &[]).unwrap();
        let b = c.call(&f("monotonic"), &[]).unwrap();
        match (a, b) {
            (Some(Value::I64(a)), Some(Value::I64(b))) => assert!((b as u64) >= (a as u64)),
            other => panic!("unexpected {other:?}"),
        }
    }
}
