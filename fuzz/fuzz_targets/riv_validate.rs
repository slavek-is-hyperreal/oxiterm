//! The Rive (`.riv`) header validator `oxiterm_proto::riv::validate`: any bytes give `Ok` or an error.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = oxiterm_proto::riv::validate(data);
});
