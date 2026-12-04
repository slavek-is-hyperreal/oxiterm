# Stage 7.2b BAD ACTOR report: the OxiDE runner (`oxide run page.thtml`)

Target: branch `oxide-runner` at 8d1f29e (`oxiterm-fb/src/{evdev,runner,script}.rs`, `device/{console,input,fbdev,mod}.rs`,
`bin/oxide.rs`, `tests/runner_counter.rs`, `docs/oxide-runner.md`). Model: Opus. Date: 2026-12-03.

Severity by reachability: the runner is a local program run by the person at the console, so "attacker" means a hostile or
broken input device, a hostile page/script author, a careless command line, or a stuck process. Nothing here is reachable
over the network.

Regression tests: `oxiterm-fb/tests/bad_actor_72b.rs` and the `ba_*` unit tests in `evdev.rs`, `script.rs`,
`device/console.rs`, `device/fbdev.rs` (run with and without `--features device`, debug and release, and the unit + runner
tests also as i686 musl binaries).

| id | severity | finding | status | commit |
|---|---|---|---|---|
| OX-01 | Medium | **Typed keys run in the shell after exit.** `KD_GRAPHICS` only stops the console drawing; whenever the keyboard is not grabbed (`--script` on a console, `--no-grab`, and the moment between start and the grab) the keys queue in the tty's line buffer, and the shell reads and runs them once `oxide` exits (`rm -rf ~` typed into a "text field" is executed). | fixed: `restore()` does `tcflush(TCIFLUSH)` on the VT | 0e1c16b |
| OX-02 | Medium | **`--max-secs nan` turned the device loop into a busy loop with no deadline:** `remaining` is NaN, `NaN <= 0` is false, and `NaN.clamp(..) as c_int` is `0`, so `poll(0)` spins forever and the safety deadline never fires. `--hold-secs inf` / negative values were accepted too. | fixed: durations must be finite and `>= 0`; `runner::poll_timeout` maps NaN to a bounded wait, never `0` | 0e1c16b |
| OX-03 | Medium | **A stuck loop cannot be stopped cleanly.** The handler only set a flag; if render or the loop never reaches `poll` again, SIGTERM does nothing and the SIGKILL that follows leaves the VT blank in graphics mode. `restore()` took a `Mutex` (not async-signal-safe; a poisoned lock skipped the grab release). SIGQUIT was not handled (default action, no restore). | fixed: grabs in an `AtomicI32` slot array, `restore()` is lock-free and async-signal-safe; a second signal restores from the handler and `_exit`s; SIGQUIT added | 0e1c16b |
| OX-04 | Low-Medium | **Device guard bypass through PNG output.** `--png /dev/fb0` (headless, works even in a build without the `device` feature) or `snapshot /dev/fb0` in a script wrote PNG bytes onto the framebuffer with neither `--really-write-device` nor `OXIDE_ALLOW_DEVICE=1`; a symlink to a device worked too, a FIFO blocked forever. Also affects `oxifb` (shared `Surface::save_png`). | fixed: PNG output goes to regular files only (checked before and after open, existing files truncated, not appended) | 0e1c16b |
| OX-05 | Low | Keys held when the grab starts: the autorepeat (value 2) of the Enter that launched `oxide` reached the page as Enter presses and could activate the focused button; key codes above `KEY_MAX` were looked up. | fixed: the mapper tracks the keys it saw pressed (bitset of `KEY_CNT`); repeat/release of unseen keys and codes `>= 0x300` are ignored | 0e1c16b |
| OX-06 | Low | `--keymap pl`: Caps Lock did not upper-case the AltGr letters (Caps + AltGr+a gave `ą`). | fixed: Caps flips the case of the Polish letters too (Caps+Shift gives lower case) | 0e1c16b |
| OX-07 | Low | Touchpad delta `ev.value - last` in `i32`: a device reporting `i32::MAX` then `i32::MIN` wraps in release (pointer moves 1 px the wrong way) and panics in debug. | fixed: difference in `f64` | 0e1c16b |
| OX-08 | Low | `restore-console --tty P` / `--tty P` opened any path read-write without `O_NOCTTY`, and `restore-console` issued `KDSETMODE` without first checking the file is a VT (a driver that understood the number would act on it). | fixed: `O_NOCTTY | O_NONBLOCK | O_CLOEXEC`, character device and a working `KDGETMODE` required before anything is written; regular file, FIFO, `/dev/null`, pty refused (tested; also verified on the i686 netbook) | 0e1c16b |
| OX-09 | Low | `--headless WxH`: `w * h * 4` in `u32` (`MemPresenter::new`) wraps; `Runner::new` allocated `sw * sh * 4` for any presenter size (OOM abort for `100000x100000`, wrap on 32-bit `usize`). | fixed: `--headless` and `Runner::new` check the surface caps (`size_ok`) first; `MemPresenter` uses `usize` saturating maths | 0e1c16b |
| OX-10 | Low | Unplugging one mouse (POLLHUP / ENODEV) ended the whole runner; an input device that floods events kept the read loop from ever returning to render. | fixed: a device that goes away is dropped (error only when none is left); at most 16 reads per device per wake-up | 0e1c16b |
| OX-11 | Low | `restore()` released grabs with `EVIOCGRAB(0)` on fds the `DeviceFeed` had already closed (the number may belong to another file by then). | fixed: `DeviceFeed` ungrabs in `Drop` before its fds close | 0e1c16b |
| OX-12 | Low | fbdev: `xoffset` of a panned virtual screen ignored; `line_length` below `xres * bpp` (or 0) accepted; `r.x + r.w` / `x1 - x0` in `FbPresenter::present` could overflow / underflow for a rectangle outside the screen; the pwrite offset sum was unchecked. Not reachable with the runner's own rectangles (they are clamped), but nothing enforced it. | fixed: `xoffset` added to the base, odd strides refused, `clip()` in u64, `row_offset()` checked, source slice `get` | 0e1c16b |
| OX-13 | Low | `load_pages` applied the 256-file cap before the extension filter: in a directory with more than 256 other entries the page was "not a readable .thtml page". Up to 256 x 4 MiB could be read on a 1 GB machine. | fixed: filter first, then cap; 32 MiB total cap | 0e1c16b |
| OX-14 | Low | A VT found already in `KD_GRAPHICS` (left by a killed run) was "restored" to graphics mode, so the console stayed blank after a clean exit. | fixed: restore always sets `KD_TEXT` | 0e1c16b |
| OX-15 | Low | Script `key +` (and `key ctrl++`) were errors ("unknown modifier"), although the parser had a branch meant for the plus key. | fixed | 0e1c16b |
| OX-16 | Info | The pointer started one pixel off a 1-px-wide screen (page centre rounds up); found by the record-stream fuzz test. | fixed: clamped at construction | 0e1c16b |
| OX-17 | Info | No `VT_SETMODE(VT_PROCESS)`: if the VT is switched by other means than the grabbed keyboard (`chvt` as root, a second keyboard plugged in later and not grabbed), the runner keeps drawing on `/dev/fb0` over the other console. Hot-plugged input devices are not picked up at all. | open (follow-up with the DRM loop) | - |
| OX-18 | Info | `SIGSTOP` / `SIGKILL` cannot be handled: a stopped runner keeps the keyboard grabbed and the VT in graphics mode until `SIGCONT` or kill + `oxide restore-console` (documented). The VT's keyboard mode (`KDSKBMODE`) is not touched; with the grab that is fine. | documented | - |
| OX-19 | Info | `--png` and `snapshot` overwrite an existing regular file without asking (normal CLI behaviour; the path comes from the person running it). The counter demo's footer says "[Q] Exit" while the runner quits on Esc / Ctrl+Q (plain `q` is text). | not changed | - |
| OX-20 | Info | evdev `SYN_DROPPED` is not handled: after a kernel buffer overflow a held button/key may stay "down" until pressed again. | open (low impact) | - |

## What held up

* **Opt-in guard.** `--really-write-device` and `OXIDE_ALLOW_DEVICE=1` are both required (each alone refused; verified on the
  i686 netbook and in `cli_refuses_nan_deadlines_absurd_sizes_and_device_png`); the only remaining bypass was PNG output
  (OX-04). `DeviceOptIn` cannot be built outside `require_opt_in`.
* **Exit paths.** Normal exit, error after the mode switch but before the grab (`?` returns drop the guard), a bad script after
  the VT is taken, panic (hook + `Drop`, idempotent), SIGINT/SIGTERM/SIGHUP during setup (flag checked at the first `wait`).
  Over SSH the VT path is refused (`/dev/tty` is a pty, `KDGETMODE` fails) before anything is written.
* **Record layout.** The record size comes from the build target's `c_ulong` (16 bytes for i686 also on an x86_64 kernel,
  24 on x86_64), not detected at run time, so a 24-byte record cannot be misread as two 16-byte ones; only the x32 ABI would
  break it (not a target). Reads from evdev return whole records; a trailing partial record is ignored; EINTR/EAGAIN handled.
* **ioctl structs.** `fb_var_screeninfo` 160 bytes, `fb_fix_screeninfo` 80 (LP64) / 68 (i386, asserted now; unit tests pass
  as i686 binaries); `EVIOCGABS` 24 bytes; `EVIOCGNAME` length handling safe for `n <= 0`.
* **Pixel formats.** 16 bpp (RGB565) is converted, not refused; 8 and 15 bpp, `nonstd`, grayscale are refused. On the
  netbook (1024x600, 32 bpp, line length 4096 != 1024*4) the scripted counter run drew correctly: `0 -> 2` by two `clickon +`,
  3 renders of 31.7 ms, 3 presents of 16 ms.
* **Absurd ABS ranges.** `min == max`, inverted and negative ranges, `i32::MIN..i32::MAX`: no division by zero, pointer always
  on screen, messages finite (400 random devices x 300 random records).
* **Scale.** `--scale` NaN/0/negative/huge is sanitised by `Rasterizer::new` (clamped to 0.25..16).
* **Links.** Only `*.thtml` files of the page's own directory are in the page index (`DirEntry::metadata` does not follow
  symlinks). `../outside.thtml`, `./../outside.thtml`, an absolute path and a symlinked sibling do not navigate; a real
  sibling does (`links_do_not_leave_the_page_directory`).
* **CPU.** After the first picture and a flushed hover, the counter page's runner asks the feed to wait with no timeout
  (`idle_runner_blocks_without_a_timeout`), which `DeviceFeed` turns into `poll(-1)`. Scripted realtime waits sleep in
  100 ms slices: 0 CPU ticks over 3 s on the netbook, `--max-secs 6` ended at 6.14 s, SIGTERM in 35 ms.

## Needs the owner's live test on the netbook console (done 2026-12-04 with virtual input devices, see [live-console-test.md](live-console-test.md))

The test user has no `input` group and no VT over SSH, so these were verified by reading the code and by unit tests only:

1. `OXIDE_ALLOW_DEVICE=1 ./oxide run counter.thtml --device /dev/fb0 --really-write-device` from Ctrl+Alt+F2 (user in `input`):
   mouse/touchpad and keyboard work, Ctrl+Alt+F1 does not switch while running, Esc returns to a working text console.
2. Type a few letters and Enter while a `--script ... --realtime --hold-secs 5` run holds the console (no grab); after it ends
   the shell must not run them (OX-01).
3. From SSH: `kill -TERM <pid>` once (clean exit). Then the second-signal path on a fresh run: `kill -STOP <pid>`,
   `kill -TERM <pid>`, `kill -INT <pid>`, `kill -CONT <pid>` (two different signals stay pending separately and arrive back
   to back, so the handler restores and exits): the console is in text mode with a cursor and an empty input line (OX-03).
4. Hold Enter a moment when starting `oxide`: the page must not activate anything (OX-05).
5. Unplug the USB mouse while running: the runner keeps going on the touchpad/keyboard (OX-10).
6. `--keymap pl` with Caps Lock: AltGr+a gives `Ą` (OX-06).
