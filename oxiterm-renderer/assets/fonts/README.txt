Spike fonts for the Phase 6 text-shaping tests (Stage 6.0). Chosen as the bundle fonts (decision recorded in docs/history/oxi-ui-plan-history.md, Stage 6.0).
Noto Sans v2.015 and Noto Sans Mono v2.014 (unhinted TTF) from
https://github.com/notofonts/latin-greek-cyrillic releases, SIL Open Font License 1.1
(the OFL.txt of each release is next to the font).

Real bold and italic faces (U.Text, not yet bundled; clients paint synthetic bold/italic until then).
Needed, same releases and OFL 1.1 as above: NotoSans-Bold.ttf, NotoSans-Italic.ttf,
NotoSans-BoldItalic.ttf, NotoSansMono-Bold.ttf (Noto Sans Mono has no italic upstream: the
mono italic slots stay None and keep the synthetic slant). Add the files here and replace the
matching `None` in `STYLED_FACES` (src/text/bundle.rs).
