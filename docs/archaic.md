# Archaic Mode: Legacy Terminals in OxiTerm

OxiTerm renders the same THTML/TCSS application across half a century of terminal hardware — from 1970s monochrome CRT terminals (`VT52`, `VT100`) and 1980s–1990s 16-colour consoles (`linux`, `cons25`, `ansi`) to modern 24-bit TrueColor emulators. Rather than maintaining separate templates, the server gracefully degrades colours, line-drawing glyphs, images, escape protocols, and mouse interactions step by step through tiers `A0`..`A5`. The last tier, `A5`, is a teletype: no screen addressing at all, the page is printed as lines and you answer with numbers.

## Levels

| Level | Era / example terminals | Colours | Line drawing | Images | Input | Status |
|---|---|---|---|---|---|---|
| A0 | 2010s–present (Kitty, WezTerm, Alacritty, Ghostty, modern xterm) | 24-bit TrueColor | Full Unicode | Kitty, Sixel, or TrueColor half-blocks (`▀▄█`) | Kitty kbd / VT, SGR 1003h+1006h mouse, drag | done |
| A1 | 2000s (xterm-256color, screen-256color, tmux-256color, Terminal.app) | 256-colour (OKLab quantized) | Full Unicode | 256-colour half-blocks (`▀▄█`) | VT/CSI keys, SGR 1003h+1006h mouse, drag | done |
| A2 | 1980s–1990s (`linux`, `cons25`, `ansi`, plain `xterm`, PuTTY/VGA) | 16-colour ANSI SGR (`30..37`, `90..97`) | CP437 / Latin-1 box drawing; width-preserving ASCII for wide/emoji | 16-colour half-blocks (`▀▄█`) | VT/CSI keys, SGR mouse, drag | done |
| A3 | Late 1970s–1980s (`vt100`, `vt102`, `vt220`) | Monochrome + attributes (`bold`, `underline`, `blink`, `reverse`) | DEC Special Graphics (`ESC ( 0` / `ESC ( B`); width-preserving ASCII | ASCII luminance ramp (` .:-=+*#%@`) | Keyboard only (`Tab`, `Shift+Tab`, arrows, `Enter`); no mouse; static panels | done |
| A4 | Mid-1970s (`vt52`, basic glass TTY) | None (no SGR attributes) | Plain 7-bit ASCII (`+`, `-`, `\|`); width-preserving ASCII | ASCII luminance ramp (` .:-=+*#%@`) | Keyboard only (`Tab`, `Shift+Tab`, `Enter`, VT52/ANSI arrows); no mouse; static panels | done |
| A5 | Early 1970s hardcopy / line-only dumb terminals (ASR-33, `dumb`, unknown or empty `TERM`) | None | Plain 7-bit ASCII text lines (`+`, `-`, `\|`) | Text label only (`[image: alt]`) | Numbered choices: type `3` + Enter; inputs ask for a value on a line | done |

## Transports

| Transport | Era | Security | Status |
|---|---|---|---|
| Modern SSH | 2000s–present (`russh`, Ed25519/Curve25519, AEAD) | Encrypted & authenticated by default | done |
| Legacy-algorithm SSH | Late 1990s–2000s retro clients (SHA-1/RSA/CBC ciphers) | Operator opt-in only; disabled by default; never for sensitive pages | planned |
| Telnet | 1970s–1990s LAN / retro machines | Cleartext; operator opt-in only, localhost/LAN bind, never for sensitive pages | planned |
| RS-232 serial gateway | 1970s–1980s physical terminals (`/dev/ttyS*` / USB-UART) | Physical-access / baud-gated; operator opt-in only; off by default | planned |

## What you lose at each level

- **A0 (Modern):** Nothing is degraded. Output is byte-identical to standard OxiTerm (`TrueColor`, full Unicode, Kitty/Sixel/half-block images, bold/underline/italic, SGR mouse, `?2026` synchronized updates, `?1049h` alternate screen).
- **A1 (256 colours):**
  - 24-bit `TrueColor` values are quantized deterministically in perceptual OKLab space to the fixed 240-entry xterm-256 cube and grayscale ramp (`16..=255`).
  - Kitty and Sixel pixel graphics are disabled; images render as 256-colour half-blocks (`▀▄█`).
  - A `<canvas>` (OxiScript `host:canvas@1`) is drawn specially: at A0 its pixel buffer is reduced to the cell grid with the documented integer box filter and drawn as half blocks; at every level from A1 on it shows the text fallback `[canvas: alt]` (printable ASCII, cut to the box) and no picture (see `docs/oxiscript/abi.md` 5.8). Known limitation: the page script and its 30-per-second frame clock keep running at every level (the label never changes, so A5 prints "(page unchanged)").
- **A2 (16 colours + CP437/Latin-1):**
  - All colours quantize deterministically in OKLab space to the fixed 16-colour ANSI/VGA palette (`0..=15`) emitted via standard SGR (`30..37`, `90..97`, `40..47`, `100..107`), with a contrast guard so distinct foreground/background pairs do not collapse into invisible text.
  - Italic SGR (`\x1b[3m`) and synchronized updates (`?2026`) are omitted.
  - Rounded/heavy box drawing (`╭╮╰╯`, `━┃`) falls back to CP437 single/double box drawing (`┌┐└┘`, `╔═╗║`); non-CP437 symbols fold to CP437/ASCII; wide emoji and CJK glyphs map to 2-column ASCII tokens so the column grid never drifts.
- **A3 (VT100 monochrome + attributes):**
  - All colour SGR sequences disappear (`fg`/`bg` reset). Bright/accent foregrounds map to bold (`\x1b[1m`), critical red alerts map to bold + blink (`\x1b[1m\x1b[5m`), and bright/accent backgrounds map to reverse video (`\x1b[7m`) so headers, badges, and progress bars remain legible.
  - Box drawing downgrades to single-line frames transmitted via VT100 DEC Special Graphics (`\x1b(0` ... `\x1b(B`); all non-ASCII Latin letters fold to 7-bit US-ASCII.
  - Images degrade to the 10-step ASCII luminance ramp (` .:-=+*#%@`).
  - Alternate screen (`?1049h`), cursor hide (`?25l`), and mouse tracking (`?1003h`/`?1006h`) are not requested.
  - Draggable floating windows (`draggable="true"`) lay out as static in-flow panels so nothing obscures underlying controls and everything is reachable with `Tab`, `Shift+Tab`, arrows, and `Enter`.
- **A4 (VT52-class plain ASCII):**
  - All SGR attributes (bold, underline, reverse, blink) are removed — zero `\x1b[...m` sequences are emitted.
  - Borders and diagrams use plain 7-bit ASCII (`+`, `-`, `|`); no `ESC ( 0` character-set switching is used.
  - Images render using the ASCII luminance ramp (` .:-=+*#%@`); draggable windows render as static panels; mouse tracking and capability probes (`DA1`, Kitty) are skipped.
  - Cursor addressing uses plain ANSI `CSI row;col H` (`\x1b[y;xH`) and `\x1b[2J\x1b[H` clear/home (chosen over 7-bit `ESC Y r c` so screens wider than 95 columns—such as 120×40—and `TERM=vt52 ssh` in modern terminal emulators work without column overflow).
- **A5 (dumb terminal / teletype):**
  - The server writes **no escape byte at all**: no cursor addressing, no clear screen, no alternate screen, no attributes, no capability probe (`DA1`, Kitty), no mouse mode. The output alphabet is printable 7-bit ASCII, `CR LF` and, as the echo of Backspace, `BS SP BS`. Anything that came from the page or an App Server is folded to printable ASCII before it is written, so a page cannot inject an escape sequence into the terminal.
  - The page is laid out at the terminal's width (a pty width below 32 columns, or none, means 72; at most 132) and printed once, top to bottom, with borders as `+-|`, trailing blanks trimmed and runs of blank lines folded into one. Images and videos become a label line (`[image: alt text]`), never a luminance picture.
  - Every focusable element gets a number `[n]`, in Tab order (at most 99). The number is written into a blank spot inside the element's frame or just left of it, and always listed in a **Choices** menu under the page (`[1] button: Live Demos`, `[2] link: 3 Step Guide`, `[3] input: Your name = "..."`). The kinds today are *button*, *link* (an action that loads a `.thtml` page or opens an address), *action* (any other element with `event-htmx`) and *input*. THTML has no checkbox or select element yet; when it gets one, it becomes a numbered choice the same way.
  - Interaction is line based, edited on the server (the SSH client is in raw mode, so the server echoes what you type): a number and Enter activates that choice; an input then asks `value:` on the next line (an empty line keeps the old value, `-` clears it, a password field is never echoed or printed); `r` prints the page again; `q` (or Ctrl-D, Ctrl-C) ends the session; `?` shows the help line. Typing `q` is not an instant quit, and Space, Tab and the arrows have no meaning.
  - **Reprint policy:** after a state change the **whole page** is printed again, not a diff (a diff of a screen is unreadable on paper). A page that did not change is not printed twice (`(page unchanged)`). A change nobody asked for (an App Server push, a timer) is printed at most once every 2 seconds; `r` always prints the latest. A pending value prompt ends when a new page is printed, and a number from an older menu is refused with a reprint.
  - Mouse input is ignored, animations and media never wake the session, an idle A5 session has no timers.
  - **Scope of this slice:** the numbered menu works over the existing modern SSH transport (`TERM=dumb ssh ...`); real teletype hardware needs the Telnet and serial transports, which are planned.

## Detection and Server Policy (O-25)

Capability resolution lives in `oxiterm_proto::style::TerminalProfile`:

1. **Client hints (`--archaic=auto`, default):**
   - `TERM` from SSH `pty-req`:
     - `dumb`, `unknown`, `network`, `lpr`, `tty33`/`tty37`-style `ttyNN`, `teletype`, or an **empty** `TERM` (no capability declared) → `A5`
     - `vt52`, `vt52-*` → `A4`
     - `vt100`, `vt102`, `vt220`, `vt240`..`vt520` → `A3`
     - `linux`, `ansi`, `cons25`, `pcansi`, `scoansi`, `cygwin`, `rxvt`, `putty`, bare `xterm`/`screen`/`tmux` (without `COLORTERM`) → `A2`
     - `*-256color` without `COLORTERM=truecolor|24bit` → `A1`
     - `*-direct`, `*-truecolor`, `xterm-kitty`, `alacritty`, `wezterm`, `foot`, `ghostty`, or `COLORTERM=truecolor|24bit` with a modern/256-colour `TERM` → `A0`
   - `COLORTERM` from SSH `env` request (`SendEnv COLORTERM`).
   - `DA1` / `DECID` / Kitty APC replies (`\x1b/Z` → `A4`; `\x1b[?1;...c` or `\x1b[?6c` → `A3`; Kitty `\x1b_G...OK` can promote `A1` → `A0` under `auto`). An archaic `TERM` (`vt100`, `vt52`, `linux`, etc.) is never upgraded to `A0` by a modern emulator's `DA1` reply, and a reply never moves a session *up* from `A5` (a dumb terminal gets no probe, so any reply is unsolicited).
   - No `TERM` at all (a connection without a pty request) stays `A0`; an *unknown* non-empty `TERM` name stays `A2` unless `COLORTERM` says otherwise.
2. **Server policy (`O-25`):**
   - The operator controls `--archaic=<A0..A5|auto>` (or `OXITERM_ARCHAIC` / `server.archaic_policy` in config).
   - When forced (e.g. `--archaic=A3`), the server decides the level unconditionally; client `TERM`, `COLORTERM`, and `DA1` replies are only advisory asks and cannot override or escalate the forced tier.

## How to try it

Force a level on the server (operator policy, O-25):

```bash
oxiterm-cli serve examples/index.thtml --port 2222 --no-auth --archaic=A3
ssh -p 2222 localhost
```

A5 forced (a teletype session for every client, whatever its `TERM`):

```bash
oxiterm-cli serve examples/index.thtml --port 2222 --no-auth --archaic=A5
```

Or run in `auto` mode (default) and connect with an emulated `TERM`:

```bash
oxiterm-cli serve examples/index.thtml --port 2222 --no-auth --archaic=auto
TERM=vt100 ssh -p 2222 localhost
TERM=vt52  ssh -p 2222 localhost
TERM=dumb  ssh -p 2222 localhost     # A5: numbered choices
TERM=linux ssh -p 2222 localhost
TERM=xterm-256color ssh -p 2222 localhost
```

## Security

- **Server decides the tier (O-25):** Client `TERM`, `COLORTERM`, and `DA1` sequences are untrusted inputs. Strings are length-capped and control-stripped; an operator-forced `--archaic` level cannot be bypassed or escalated by client probes.
- **Archaic transports are out of scope for this slice and off by default:** Legacy-algorithm SSH, Telnet, and RS-232 serial gateways require explicit operator opt-in, must never be enabled by default, and must never expose authentication or sensitive pages over unencrypted transports.
- **No mouse or capability-probe injection:** At `A3`..`A5`, the server does not request SGR mouse tracking, Kitty keyboard/graphics, or alternate screen modes.
