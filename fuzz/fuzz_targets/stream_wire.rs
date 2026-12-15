//! The Stream Media Packet (SMP, `0x40`..`0x44`) wire decoder and fragment reassembler
//! (`oxiterm-proto/src/stream.rs`). Never panics; every decoded packet re-encodes and
//! round-trips identically, and reassembly memory stays strictly bounded.
#![no_main]
use libfuzzer_sys::fuzz_target;
use oxiterm_proto::stream::{FragmentReassembler, StreamPacket};

fuzz_target!(|data: &[u8]| {
    if let Ok(pkt) = StreamPacket::decode(data) {
        let again = pkt.encode().expect("every decoded SMP packet must re-encode");
        let round = StreamPacket::decode(&again).expect("a re-encoded SMP packet must decode");
        assert_eq!(pkt, round);
        if let StreamPacket::Data(ref d) = pkt {
            let mut reasm = FragmentReassembler::new(64 * 1024);
            let _ = reasm.push(d);
            assert!(reasm.buffered_len() <= 64 * 1024);
        }
    }
});
