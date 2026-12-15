//! D-63: the housekeeping policy of `oxinative bench` must run under the limits the `OxiPerf` harness gives wasmi, not
//! `Limits::default()`, so both engines make the same collector decisions.

use oxiscript_native_host::*;
use oxiscript_runtime::Limits;

/// The `Limits` of `oxiscript-perf` `child::Wasmi::with_metering` (metered), written out here independently.
fn harness_limits() -> Limits {
    Limits { fuel_per_call: u64::MAX / 4, max_memory_pages: 8192, ..Default::default() }
}

#[test]
fn bench_limits_equal_the_wasmi_harness_limits_and_not_the_defaults() {
    assert_eq!(format!("{:?}", bench_limits(8192)), format!("{:?}", harness_limits()));
    assert_ne!(format!("{:?}", bench_limits(8192)), format!("{:?}", Limits::default()));
}

#[test]
fn the_ffi_installs_them_in_the_open_host() {
    assert_eq!(unsafe { oxih_open(std::ptr::null(), 0, std::ptr::null(), std::ptr::null(), 0, std::ptr::null_mut(), std::ptr::null_mut()) }, 0);
    assert_eq!(format!("{:?}", current_limits().unwrap()), format!("{:?}", Limits::default()), "before: the defaults");
    oxih_set_bench_limits(8192);
    assert_eq!(format!("{:?}", current_limits().unwrap()), format!("{:?}", harness_limits()));
}
