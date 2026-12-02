//! BAD ACTOR 2026-11-30 (U.Archaic): level detection, DA1/Kitty replies and the O-25 rule
//! ("the server decides the level, the client may only ask").

#[path = "../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;
use oxiterm_proto::style::{ArchaicLevel, ArchaicPolicy, TerminalProfile};

const LEVELS: [ArchaicLevel; 6] = [ArchaicLevel::A0, ArchaicLevel::A1, ArchaicLevel::A2, ArchaicLevel::A3, ArchaicLevel::A4, ArchaicLevel::A5];

/// Reply fragments a client can forge: DA1 classes, VT52 ident, Kitty OK, Sixel, junk.
const PIECES: &[&[u8]] = &[
    b"\x1b[?1;2c", b"\x1b[?6c", b"\x1b[?62;4c", b"\x1b[?64;1;2;6;9;15;22c", b"\x1b[?65;1;9c", b"\x1b/Z", b"\x1b/K",
    b"\x1b_Gi=31;OK\x1b\\", b"\x1b_Gi=31;EINVAL\x1b\\", b"OK", b";4;", b";4c", b"\x1b[?", b"c", b"\xff\xfe", b"\x00",
    b"\x9b?64c", b"\x1b[?63", b";", b"\x1b",
];

fn rng(seed: &mut u64, m: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed % m as u64) as usize
}

fn check_within(p: &TerminalProfile, lvl: ArchaicLevel, ctx: &str) {
    assert_eq!(p.archaic_level, lvl, "{ctx}");
    assert_eq!(p.color_depth, lvl.color_depth(), "{ctx}");
    if !lvl.allows_mouse() {
        assert!(!p.supports_sgr_mouse, "{ctx}: mouse at {lvl:?}");
    }
    if !lvl.allows_graphics() {
        assert!(!p.supports_kitty_gfx && !p.supports_sixel, "{ctx}: graphics at {lvl:?}");
    }
}

/// Held: under `--archaic <level>` no TERM/COLORTERM hint and no sequence of forged,
/// fragmented, repeated or oversized replies changes the level or grants a capability the
/// level does not allow (20k random reply streams per level).
#[test]
fn bad_actor_archaic_forced_level_never_moves_fuzz() {
    let mut seed = fuzz_seed::seed("bad_actor_archaic_forced_level_never_moves_fuzz", 0xDEAD_BEEF_1234_5678u64);
    for lvl in LEVELS {
        for i in 0..3000 {
            let mut p = TerminalProfile::default();
            let terms = [Some("xterm-kitty"), Some("dumb"), Some("vt52"), Some(""), None, Some("xterm-256color")];
            p.resolve_archaic(terms[i % terms.len()], Some("truecolor"), ArchaicPolicy::Forced(lvl));
            for _ in 0..(1 + rng(&mut seed, 6)) {
                let mut reply = Vec::new();
                for _ in 0..(1 + rng(&mut seed, 5)) {
                    reply.extend_from_slice(PIECES[rng(&mut seed, PIECES.len())]);
                }
                if rng(&mut seed, 50) == 0 {
                    reply.extend(std::iter::repeat(b';').take(100_000));
                }
                p.parse_da1_response(&reply);
                // a late env request / repeated pty-req
                if rng(&mut seed, 4) == 0 {
                    p.resolve_archaic(Some("xterm-kitty"), Some("truecolor"), ArchaicPolicy::Forced(lvl));
                }
                check_within(&p, lvl, &format!("forced {lvl:?} reply {:?}", String::from_utf8_lossy(&reply)));
            }
        }
    }
}

/// Held: under `auto`, a dumb terminal (A5) is never promoted by any reply.
#[test]
fn bad_actor_archaic_auto_a5_never_promoted_fuzz() {
    let mut seed = 42u64;
    for _ in 0..5000 {
        let mut p = TerminalProfile::default();
        p.resolve_archaic(Some("dumb"), Some("truecolor"), ArchaicPolicy::Auto);
        let mut reply = Vec::new();
        for _ in 0..(1 + rng(&mut seed, 8)) {
            reply.extend_from_slice(PIECES[rng(&mut seed, PIECES.len())]);
        }
        p.parse_da1_response(&reply);
        check_within(&p, ArchaicLevel::A5, &format!("{:?}", String::from_utf8_lossy(&reply)));
    }
}

/// A-04: `parse_da1_response` documents "a reply only ever moves a session towards a more
/// constrained level", but under `auto` a forged Kitty graphics `OK` promotes an `A1`
/// (`xterm-256color`) session to `A0` with TrueColor and Kitty graphics, at any time (no probe
/// needs to be outstanding: replies are accepted whenever they arrive, repeatedly).
#[test]
fn bad_actor_archaic_unsolicited_kitty_reply_promotes_auto_a1() {
    let mut p = TerminalProfile::default();
    p.resolve_archaic(Some("xterm-256color"), None, ArchaicPolicy::Auto);
    assert_eq!(p.archaic_level, ArchaicLevel::A1);
    p.parse_da1_response(b"\x1b_Gi=31;OK\x1b\\");
    assert_eq!(p.archaic_level, ArchaicLevel::A1, "a client reply promoted the level (graphics={})", p.supports_kitty_gfx);
}

/// A-05: a late `env COLORTERM` request (SSH allows it any time) re-runs detection from scratch
/// and undoes a DA1 downgrade: a terminal that answered as a VT100 (A3) is back at A0.
#[test]
fn bad_actor_archaic_late_colorterm_undoes_da1_downgrade() {
    let mut p = TerminalProfile::default();
    p.resolve_archaic(Some("xterm-256color"), None, ArchaicPolicy::Auto);
    p.parse_da1_response(b"\x1b[?1;2c");
    assert_eq!(p.archaic_level, ArchaicLevel::A3);
    p.resolve_archaic(None, Some("truecolor"), ArchaicPolicy::Auto);
    assert_eq!(p.archaic_level, ArchaicLevel::A3, "a late COLORTERM hint re-promoted the session");
}

/// Held: hostile TERM / COLORTERM values (huge, controls, ESC, NUL, bidi, non-ASCII,
/// look-alikes) never panic, are stored sanitised (<= 64 chars, no controls) and never reach
/// A0 by themselves.
#[test]
fn bad_actor_archaic_hostile_term_values() {
    let huge = "x".repeat(1_000_000);
    let cases: Vec<String> = vec![
        huge.clone(),
        "xterm-kitty\u{1b}[31m".into(),
        "\u{0}xterm-kitty".into(),
        "xterm\u{202e}ytt".into(),
        "tty\u{0661}".into(),
        "ttY".into(),
        "t".into(),
        "\u{130}".into(),
        "x\u{2028}terminal".into(),
        "kitty\u{200b}".into(),
    ];
    for t in &cases {
        let mut p = TerminalProfile::default();
        p.resolve_archaic(Some(t), Some(&huge), ArchaicPolicy::Auto);
        let stored = p.term_name.clone().unwrap_or_default();
        assert!(stored.chars().count() <= 64 && !stored.chars().any(char::is_control), "{t:?} -> {stored:?}");
        assert!(p.colorterm.as_deref().map_or(0, |c| c.chars().count()) <= 64);
    }
    // a control char inside a real name must not turn it into the name (`xterm-kitty` + ESC...)
    let mut p = TerminalProfile::default();
    p.resolve_archaic(Some("dumb\u{1b}"), None, ArchaicPolicy::Auto);
    assert_eq!(p.archaic_level, ArchaicLevel::A5, "dumb + ESC is still dumb after sanitising");
}

/// A-06: the stored TERM keeps Unicode format characters (bidi overrides, zero-width): only
/// `char::is_control` (Cc) is removed. `term_name` is diagnostic text (logs, admin views): it
/// should be printable ASCII. Catalogue rows 4.1 / 4.3.
#[test]
fn bad_actor_archaic_term_name_keeps_bidi_controls() {
    let mut p = TerminalProfile::default();
    p.resolve_archaic(Some("xterm\u{202e}lmth.exe\u{200b}"), None, ArchaicPolicy::Auto);
    let stored = p.term_name.unwrap();
    assert!(stored.chars().all(|c| (' '..='~').contains(&c)), "{stored:?}");
}
