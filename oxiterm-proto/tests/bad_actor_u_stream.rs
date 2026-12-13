//! BAD ACTOR adversarial tests for Stage U.Stream Part 1 (`oxiterm-proto`).
//!
//! Each test targets a specific vulnerability class (BA-US1-01..04, BA-US1-06, BA-US1-11)
//! plus deterministic seeded fuzzing of the `0x40`..`0x44` parsers, `FragmentReassembler`,
//! and `StreamBackpressureQueue`.

use oxiterm_proto::pathsafe::media_src_is_plain;
use oxiterm_proto::stream::{
    data_flags, open_flags, param_tag, FragmentReassembler, QueuePushOutcome, ReassemblyError,
    ServerStreamLimits, StreamBackpressureQueue, StreamCap, StreamCaps, StreamClose,
    StreamCloseReason, StreamCtrl, StreamCtrlOp, StreamData, StreamOpen, StreamPacket,
    StreamParam, StreamRect, CODEC_JPEG, KIND_VIDEO, MAX_STREAM_PACKET_BYTES, OP_STREAM_CAPS,
    OP_STREAM_CLOSE, OP_STREAM_CTRL, OP_STREAM_DATA, OP_STREAM_OPEN,
};

#[test]
fn ba_us1_01_rejects_huge_and_non_finite_stream_rects() {
    for bad in [
        StreamRect::new(f32::MAX, 0.0, 10.0, 10.0),
        StreamRect::new(0.0, -f32::MAX, 10.0, 10.0),
        StreamRect::new(0.0, 0.0, 1.0e38, 10.0),
        StreamRect::new(0.0, 0.0, 10.0, 1.0e38),
        StreamRect::new(1.0e6, 0.0, 10.0, 10.0),
        StreamRect::new(0.0, 0.0, 1.0e6, 10.0),
        StreamRect::new(f32::NAN, 0.0, 10.0, 10.0),
        StreamRect::new(f32::INFINITY, 0.0, 10.0, 10.0),
        StreamRect::new(f32::NEG_INFINITY, 0.0, 10.0, 10.0),
        StreamRect::new(0.0, 0.0, -0.1, 10.0),
        StreamRect::new(0.0, 0.0, 10.0, -0.1),
    ] {
        assert!(!bad.is_valid(), "hostile rect {bad:?} must be rejected");
    }

    // Craft a raw 0x41 STREAM_OPEN wire packet with x=1e38, w=1e38 (finite, yet overflows x+w to Inf).
    let mut open = StreamPacket::Open(StreamOpen {
        stream_id: 1,
        kind: KIND_VIDEO.into(),
        codec: CODEC_JPEG.into(),
        target: 1,
        rect: StreamRect::new(1.0, 2.0, 10.0, 5.0),
        flags: 0,
        params: vec![],
    })
    .encode()
    .unwrap();
    // Header: 1 + 4 + (1+5) + (1+10) + 4 = 26 -> rect is bytes 26..42.
    open[26..30].copy_from_slice(&1.0e38f32.to_le_bytes());
    open[34..38].copy_from_slice(&1.0e38f32.to_le_bytes());
    assert!(
        StreamPacket::decode(&open).is_err(),
        "0x41 STREAM_OPEN with 1e38 rect must be rejected"
    );

    // Same inside 0x43 UpdateRect TLV.
    let mut ctrl = StreamPacket::Ctrl(StreamCtrl::update_rect(
        1,
        StreamRect::new(1.0, 2.0, 10.0, 5.0),
        None,
    ))
    .encode()
    .unwrap();
    // Header: 1 + 4 + 1 + 1 + 3 = 10 -> rect TLV payload is 10..26.
    ctrl[18..22].copy_from_slice(&f32::MAX.to_le_bytes());
    assert!(
        StreamPacket::decode(&ctrl).is_err(),
        "0x43 UpdateRect with f32::MAX width must be rejected"
    );
}

#[test]
fn ba_us1_02_rejects_contradictory_fields_and_duplicate_tlvs() {
    // 1. 0x42 STREAM_DATA with neither FRAGMENT nor END_OF_UNIT (flags = 0 or KEY only).
    for flags in [0u8, data_flags::KEY, data_flags::DROPPABLE] {
        let mut raw = Vec::new();
        raw.push(OP_STREAM_DATA);
        raw.extend_from_slice(&1u32.to_le_bytes()); // stream_id
        raw.extend_from_slice(&1u32.to_le_bytes()); // seq
        raw.extend_from_slice(&0u64.to_le_bytes()); // ts_us
        raw.push(flags);
        raw.extend_from_slice(&2u32.to_le_bytes()); // len
        raw.extend_from_slice(&[0xFF, 0xD8]);
        assert!(
            StreamPacket::decode(&raw).is_err(),
            "0x42 with flags={flags:#04x} (neither FRAGMENT nor END_OF_UNIT) must be rejected"
        );
    }

    // 2. 0x42 STREAM_DATA with FRAGMENT flag and 0-byte payload (empty fragment flood vector).
    let mut empty_frag = Vec::new();
    empty_frag.push(OP_STREAM_DATA);
    empty_frag.extend_from_slice(&1u32.to_le_bytes());
    empty_frag.extend_from_slice(&1u32.to_le_bytes());
    empty_frag.extend_from_slice(&0u64.to_le_bytes());
    empty_frag.push(data_flags::FRAGMENT);
    empty_frag.extend_from_slice(&0u32.to_le_bytes());
    assert!(
        StreamPacket::decode(&empty_frag).is_err(),
        "0x42 empty FRAGMENT packet must be rejected"
    );

    // 3. 0x43 STREAM_CTRL missing required params for typed ops.
    for op in [
        StreamCtrlOp::Credit,
        StreamCtrlOp::UpdateRect,
        StreamCtrlOp::Reject,
        StreamCtrlOp::Seek,
    ] {
        let raw = [OP_STREAM_CTRL, 1, 0, 0, 0, op as u8, 0];
        assert!(
            StreamPacket::decode(&raw).is_err(),
            "0x43 {op:?} without required TLV param must be rejected"
        );
    }

    // 4. 0x41 STREAM_OPEN with zero width/height/fps or duplicate known TLV tags.
    let zero_w = StreamPacket::Open(StreamOpen {
        stream_id: 1,
        kind: KIND_VIDEO.into(),
        codec: CODEC_JPEG.into(),
        target: 1,
        rect: StreamRect::new(0.0, 0.0, 10.0, 5.0),
        flags: 0,
        params: vec![StreamParam::Width(0)],
    });
    assert!(
        zero_w.encode().and_then(|b| StreamPacket::decode(&b)).is_err(),
        "0x41 Width(0) must be rejected"
    );

    let dup_tlv = StreamPacket::Open(StreamOpen {
        stream_id: 1,
        kind: KIND_VIDEO.into(),
        codec: CODEC_JPEG.into(),
        target: 1,
        rect: StreamRect::new(0.0, 0.0, 10.0, 5.0),
        flags: 0,
        params: vec![StreamParam::Width(320), StreamParam::Width(640)],
    });
    assert!(
        dup_tlv.encode().and_then(|b| StreamPacket::decode(&b)).is_err(),
        "0x41 duplicate Width TLV must be rejected"
    );

    // 5. 0x40 STREAM_CAPS with duplicate `kind` entries.
    let dup_caps = StreamPacket::Caps(StreamCaps {
        max_streams: 4,
        entries: vec![
            StreamCap {
                kind: KIND_VIDEO.into(),
                codecs: vec![CODEC_JPEG.into()],
                max_width: 640,
                max_height: 480,
                max_fps: 30,
                max_payload_bytes: 65536,
            },
            StreamCap {
                kind: KIND_VIDEO.into(),
                codecs: vec![CODEC_JPEG.into()],
                max_width: 1920,
                max_height: 1080,
                max_fps: 30,
                max_payload_bytes: 1_048_576,
            },
        ],
    });
    assert!(
        dup_caps.encode().and_then(|b| StreamPacket::decode(&b)).is_err(),
        "0x40 duplicate kind entries must be rejected"
    );
}

#[test]
fn ba_us1_03_fragment_reassembler_rejects_empty_flood_count_exhaustion_and_stream_splice() {
    let mut r = FragmentReassembler::new(1024 * 1024);

    // 1. Empty fragment must be rejected immediately (no infinite zero-byte stall).
    let res = r.push(&StreamData {
        stream_id: 1,
        seq: 1,
        ts_us: 0,
        flags: data_flags::FRAGMENT,
        payload: vec![],
    });
    assert_eq!(res, Err(ReassemblyError::UnexpectedPacket));

    // 2. Micro-fragment flood (> MAX_FRAGMENTS_PER_UNIT 1-byte fragments) must error out.
    let mut hit_err = false;
    for seq in 1..=2000u32 {
        match r.push(&StreamData {
            stream_id: 1,
            seq,
            ts_us: 0,
            flags: data_flags::FRAGMENT,
            payload: vec![0xAA],
        }) {
            Ok(None) => {}
            Err(ReassemblyError::SizeLimitExceeded) => {
                hit_err = true;
                break;
            }
            other => panic!("unexpected reassembly result on micro-fragment flood: {other:?}"),
        }
    }
    assert!(hit_err, "micro-fragment flood must be bounded by a max fragment count");

    // 3. Cross-stream splicing: fragment 1 on stream 1, fragment 2 on stream 2 must fail!
    assert_eq!(
        r.push(&StreamData {
            stream_id: 1,
            seq: 10,
            ts_us: 0,
            flags: data_flags::KEY | data_flags::FRAGMENT,
            payload: vec![1, 2, 3],
        }),
        Ok(None)
    );
    assert_eq!(
        r.push(&StreamData {
            stream_id: 2,
            seq: 11,
            ts_us: 0,
            flags: data_flags::FRAGMENT | data_flags::END_OF_UNIT,
            payload: vec![4, 5, 6],
        }),
        Err(ReassemblyError::UnexpectedPacket),
        "fragments from different stream_ids must never splice together"
    );

    // 4. Out-of-order fragment resets state cleanly and releases buffered capacity.
    assert_eq!(
        r.push(&StreamData {
            stream_id: 1,
            seq: 20,
            ts_us: 0,
            flags: data_flags::FRAGMENT,
            payload: vec![0xBB; 64 * 1024],
        }),
        Ok(None)
    );
    assert_eq!(
        r.push(&StreamData {
            stream_id: 1,
            seq: 25, // gap / out-of-order
            ts_us: 0,
            flags: data_flags::FRAGMENT | data_flags::END_OF_UNIT,
            payload: vec![0xCC],
        }),
        Err(ReassemblyError::SequenceMismatch)
    );
    assert_eq!(r.buffered_capacity(), 0, "reset after error must release heap buffer");
}

#[test]
fn ba_us1_04_negotiate_rejects_unusable_tiny_payload_cap() {
    let caps = StreamCaps {
        max_streams: 4,
        entries: vec![StreamCap {
            kind: KIND_VIDEO.into(),
            codecs: vec![CODEC_JPEG.into()],
            max_width: 640,
            max_height: 480,
            max_fps: 24,
            max_payload_bytes: 1, // hostile 1-byte cap
        }],
    };
    assert!(
        caps.negotiate(KIND_VIDEO, &[CODEC_JPEG], &ServerStreamLimits::default()).is_none(),
        "tiny 1-byte max_payload_bytes must be refused during negotiation"
    );
}

#[test]
fn ba_us1_06_backpressure_queue_enforces_hard_bounds_for_non_droppable_items() {
    let mut q: StreamBackpressureQueue<Vec<u8>> = StreamBackpressureQueue::new(2, 1024);

    // Non-droppable item larger than max_bytes must be refused, NEVER stored.
    let big = q.push(2048, false, true, vec![0u8; 2048]);
    assert_eq!(big, QueuePushOutcome::DroppedIncoming);
    assert_eq!(q.len(), 0);
    assert_eq!(q.queued_bytes(), 0);

    // Fill queue with 2 non-droppable items, then push 100 more non-droppable items.
    assert_eq!(q.push(400, false, true, vec![1u8; 400]), QueuePushOutcome::Enqueued);
    assert_eq!(q.push(400, false, false, vec![2u8; 400]), QueuePushOutcome::Enqueued);
    for _ in 0..100 {
        let outcome = q.push(400, false, false, vec![3u8; 400]);
        assert_eq!(outcome, QueuePushOutcome::DroppedIncoming);
        assert!(q.len() <= 2, "queue exceeded max_frames: {}", q.len());
        assert!(q.queued_bytes() <= 1024, "queue exceeded max_bytes: {}", q.queued_bytes());
    }
}

#[test]
fn ba_us1_11_media_src_rejects_newlines_control_chars_and_inner_colons() {
    for bad in [
        "assets/clip\n.mp4",
        "assets/clip\r.mp4",
        "assets/clip\r\n.mp4",
        "assets/bad\x07.mp4",
        "assets/bad\x1b.mp4",
        "assets/bad\x7f.mp4",
        "assets/concat:a.mp4|b.mp4",
        "assets/http:foo.mp4",
    ] {
        assert!(!media_src_is_plain(bad), "media_src_is_plain must reject {bad:?}");
    }
    assert!(media_src_is_plain("assets/clip.mp4"));
    assert!(media_src_is_plain("../assets/clip-01_test.mp4"));
}

struct XorShift64(u64);

impl XorShift64 {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn byte(&mut self) -> u8 {
        (self.next() & 0xff) as u8
    }
    fn usize(&mut self, max: usize) -> usize {
        (self.next() as usize) % max.max(1)
    }
}

fn fuzz_seed_corpus() -> Vec<Vec<u8>> {
    vec![
        StreamPacket::Caps(StreamCaps {
            max_streams: 4,
            entries: vec![StreamCap {
                kind: KIND_VIDEO.into(),
                codecs: vec![CODEC_JPEG.into()],
                max_width: 640,
                max_height: 480,
                max_fps: 24,
                max_payload_bytes: 65536,
            }],
        })
        .encode()
        .unwrap(),
        StreamPacket::Open(StreamOpen {
            stream_id: 1,
            kind: KIND_VIDEO.into(),
            codec: CODEC_JPEG.into(),
            target: 5,
            rect: StreamRect::new(1.0, 2.0, 20.0, 10.0),
            flags: open_flags::DROPPABLE | open_flags::ORDERED,
            params: vec![
                StreamParam::Width(320),
                StreamParam::Height(240),
                StreamParam::Fps(24),
                StreamParam::Label("demo".into()),
                StreamParam::Clip(StreamRect::new(0.0, 0.0, 80.0, 24.0)),
            ],
        })
        .encode()
        .unwrap(),
        StreamPacket::Data(StreamData {
            stream_id: 1,
            seq: 1,
            ts_us: 42,
            flags: data_flags::KEY | data_flags::END_OF_UNIT | data_flags::DROPPABLE,
            payload: vec![0xFF, 0xD8, 0xFF, 0xD9],
        })
        .encode()
        .unwrap(),
        StreamPacket::Ctrl(StreamCtrl::credit(1, 4)).encode().unwrap(),
        StreamPacket::Ctrl(StreamCtrl::update_rect(
            1,
            StreamRect::new(2.0, 3.0, 10.0, 5.0),
            None,
        ))
        .encode()
        .unwrap(),
        StreamPacket::Close(StreamClose {
            stream_id: 1,
            reason: StreamCloseReason::Normal,
            text: "bye".into(),
        })
        .encode()
        .unwrap(),
    ]
}

#[test]
fn ba_us1_fuzz_stream_decoders_and_state_machines() {
    let seeds = fuzz_seed_corpus();

    let mut rng = XorShift64(0xBAD_AC70_57EA_1234);
    let mut reassembler = FragmentReassembler::new(4096);
    let mut queue: StreamBackpressureQueue<usize> = StreamBackpressureQueue::new(2, 2048);

    // 1. All single-byte truncations and extensions of valid seeds must never panic.
    for seed in &seeds {
        for cut in 0..seed.len() {
            let _ = StreamPacket::decode(&seed[..cut]);
        }
        let mut ext = seed.clone();
        ext.push(0x00);
        assert!(StreamPacket::decode(&ext).is_err());
    }

    // 2. Oversized packet (> 4 MiB) rejected immediately without allocating payload.
    let oversized = vec![OP_STREAM_DATA; MAX_STREAM_PACKET_BYTES + 1];
    assert!(StreamPacket::decode(&oversized).is_err());

    // 3. 15,000 random + mutated inputs.
    for i in 0..15_000usize {
        let mut buf = if i % 3 == 0 {
            let mut b = seeds[i % seeds.len()].clone();
            let flips = 1 + rng.usize(6);
            for _ in 0..flips {
                if !b.is_empty() {
                    let pos = rng.usize(b.len());
                    b[pos] ^= 1u8 << rng.usize(8);
                }
            }
            if rng.usize(4) == 0 && !b.is_empty() {
                let new_len = rng.usize(b.len());
                b.truncate(new_len);
            } else if rng.usize(4) == 0 {
                let extra = 1 + rng.usize(16);
                for _ in 0..extra {
                    b.push(rng.byte());
                }
            }
            b
        } else {
            let len = rng.usize(96);
            let mut b = Vec::with_capacity(len);
            if len > 0 {
                let ops = [OP_STREAM_CAPS, OP_STREAM_OPEN, OP_STREAM_DATA, OP_STREAM_CTRL, OP_STREAM_CLOSE, param_tag::CLIP];
                b.push(ops[rng.usize(ops.len())]);
                for _ in 1..len {
                    b.push(rng.byte());
                }
            }
            b
        };

        if let Ok(pkt) = StreamPacket::decode(&buf) {
            let reencoded = pkt.encode().expect("every decoded packet must re-encode");
            let redecoded = StreamPacket::decode(&reencoded).expect("re-encoded packet must decode");
            assert_eq!(pkt, redecoded, "round-trip mismatch for {pkt:?}");
            if let StreamPacket::Data(ref d) = pkt {
                let _ = reassembler.push(d);
                assert!(reassembler.buffered_len() <= 4096);
                let droppable = (d.flags & data_flags::DROPPABLE) != 0;
                let is_key = (d.flags & data_flags::KEY) != 0;
                let _ = queue.push(d.payload.len(), droppable, is_key, i);
                assert!(queue.len() <= 2);
                assert!(queue.queued_bytes() <= 2048);
                if rng.usize(3) == 0 {
                    let _ = queue.pop_ready();
                }
            }
        }
        buf.clear();
    }
}
