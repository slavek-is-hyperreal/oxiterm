Spike fonts for the Phase 6 text-shaping tests (Stage 6.0). Chosen as the bundle fonts (decision recorded in docs/history/oxi-ui-plan-history.md, Stage 6.0).
Noto Sans v2.015 and Noto Sans Mono v2.014 (unhinted TTF) from
https://github.com/notofonts/latin-greek-cyrillic releases, SIL Open Font License 1.1
(the OFL.txt of each release is next to the font).

Real bold and italic faces (U.Text, bundled 2026-12-13 with the owner's consent): NotoSans-Bold.ttf,
NotoSans-Italic.ttf, NotoSans-BoldItalic.ttf (Noto Sans v2.015) and NotoSansMono-Bold.ttf (Noto Sans Mono
v2.014), unhinted TTF from the same releases and under the same OFL 1.1 as the Regular faces (the Regular
files of those release archives are byte-identical to the ones here). Noto Sans Mono has no italic upstream:
the mono italic slots in `STYLED_FACES` (src/text/bundle.rs) stay None and keep the synthetic slant.
SHA-256: NotoSans-Bold 87cb2d84472a7d66da659ee47b6cdb9552326e8c128245231f191b6ac72529d9,
NotoSans-Italic 678288f868807d4d64a6f3b51466871d117d915780381ce9d0ed4b3bcbd06d37,
NotoSans-BoldItalic 3d367743f371f28671d2764e911a53d7c20ec9b6aa8791d059e7090389fc52a5,
NotoSansMono-Bold 1100772b2f79c102402a1011df5e2226517d0f40ac553a25fb12fdbad8c11b85.
