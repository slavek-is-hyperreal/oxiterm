# 7.2b OxiDE runner: live console test on the i686 netbook (2026-12-04)

The six owner checklist items of the [BAD ACTOR round](bad-actor-oxide-runner.md), run without a human on the
i686 netbook (Celeron M 900 MHz, 989 MB, i915 fbdev 1024x600 32 bpp, kernel 5.10 antiX, real VT 8) with **virtual input devices**
created through `/dev/uinput`. The build under test is the 7.2b `oxide` for `i686-unknown-linux-musl` (no code changed by this test).

## Method

* A small injector (Python 3, already on the netbook, so nothing was downloaded; a Rust tool was not needed) created a virtual
  keyboard (with `EV_REP`, so the kernel autorepeats like a real one) and a virtual relative mouse, and took commands from a FIFO:
  `tap K`, `down K`, `up K`, `rep K` (a value-2 autorepeat record), `chord ctrl+alt+f1`, `type text`, `move DX DY`,
  `moveto DX DY`, `click`, `destroy mouse|kbd`, `quit`. It is a throwaway test tool and lives outside the repository.
* `oxide` ran on a free VT (`openvt -c 8 -s`) with `--tty /dev/tty8`; the framebuffer was dumped with `dd` and converted
  to PNG; the VT mode was read with a `KDGETMODE` probe; the active VT with `fgconsole`.
* **Positive controls**, so that "nothing happened" means something: (a) with no `oxide`, the injected `chord ctrl+alt+f3` switched
  the VT 2 -> 3 (`fgconsole`); (b) with no `oxide`, `bash -c 'read -t 3 x && echo LEAKED:$x || echo CLEAN'` on a VT with
  `hello` + Enter injected into it printed `LEAKED:hello` (the injected keys do reach the shell of the active VT).
  (A first attempt used `dash`, whose `read` has no `-t`: false CLEAN, caught and redone with `bash`.)

## Results

| # | Item | Result | Evidence |
|---|---|---|---|
| 1a | Keyboard works | PASS | `tap tab`, `tap enter` on the `+` button: counter 0 -> 1 (framebuffer dump) |
| 1b | Mouse click on `+` | PASS | pointer homed with `move -3000 -3000`, walked to the `+` (320, 430), `click`: counter 1 -> 2, pointer drawn on the button |
| 1c | Ctrl+Alt+F1 does not switch | PASS | `chord ctrl+alt+f1` while running: `fgconsole` stays 8 (control: without `oxide` the injected chord Ctrl+Alt+F3, not F1, switched 2 -> 3) |
| 1d | Esc returns a working text console | PASS | after `tap esc`: process gone, `KDGETMODE` = KD_TEXT, framebuffer shows the shell text and a visible cursor; `type working` + Enter reached a shell on that VT (`ALIVE:working` written by it), so line discipline and keyboard mode are intact |
| 2 | Keys typed during a `--script --realtime --hold-secs 5` run do not reach the shell | PASS | `rm hello` + Enter injected at 2 s of the 5.2 s run, then `read -t 2` on the same VT: `CLEAN` (control: `LEAKED:hello` without the flush path) |
| 3a | `kill -TERM` | PASS | exit, KD_TEXT, a shell on the VT then read `ok` typed afterwards (`ALIVE:ok`: the keyboard and the line discipline work; nothing was typed during this run, so leakage is covered by item 2 only) |
| 3b | `kill -STOP`, `-TERM`, `-INT`, `-CONT` | PASS | process gone after 2 s, KD_TEXT, `ALIVE:ok` again (the second-signal path restores and exits; no stats line, as documented) |
| 4 | Enter held at start activates nothing | PASS | `down enter` before `oxide` starts, six `rep enter` autorepeats and `up enter` after: counter stays 0. Control: a plain `tap enter` on the same start state changed it to -1 (the page used there is the counter demo without the Back link, so the initial focus is on a button that Enter would activate) |
| 5 | Destroying the virtual mouse | PASS | `destroy mouse` (device gone from `/proc/bus/input/devices`): `oxide` still running 1.5 s later and again after about 4 s of keyboard input, which typed into the page |
| 6 | `--keymap pl`, Caps Lock, AltGr | PASS | in the input demo's text field: `ab`, AltGr+a, Caps, AltGr+a, AltGr+s gives `ab` `ą` `Ą` `Ś` (framebuffer dump) |

## Measurements (counter demo, netbook)

* Idle in `poll(-1)`: **0 CPU ticks in 10 s** (`/proc/PID/stat`).
* Peak RSS (`VmHWM`) 16.8 MB, current 14.5 MB.
* `--stats` of the item-1 interactive run: 5 renders at 32.8 ms each, 51 presents at 1.26 ms each (46 of them cursor-only),
  1.05 Mpx presented. Scripted: 1 render 35.8 ms, 1 full present 37 ms.

## Notes

* The input demo's footer shows `l ne 1/6` (the `i` of `line` is missing). The same picture comes out of a headless run (`--headless 1024x600 --png`, no device), so it is a rasterizer or font issue, not the fbdev present path; out of scope for 7.2b, not investigated further.
* `openvt -c N -s` refuses a VT that is currently in the foreground (it counts as in use): switch away first.
* Fixture of the commands behind items 4 to 6 (injector input, one command per line):
  `down enter` / `rep enter` x6 / `up enter`; `destroy mouse`; `tap tab` x2, `type ab`, `chord altgr+a`, `tap caps`, `chord altgr+a`, `chord altgr+s`.
