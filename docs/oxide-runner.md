# OxiDE runner: `oxide run page.thtml` (stage 7.2b)

An interactive OxiUI page on the bare Linux console: no X11, no Wayland, no browser, no server.

```
evdev records --> InputMapper --> web-protocol messages --> LocalSession (core, local mode)
                                                                   |
                                                    DisplayList (only when it changed)
                                                                   |
screen: /dev/fb0  <-- row band / cursor rectangle <-- Rasterizer (7.2 software sink)
```

Code: `oxiterm-fb/src/evdev.rs` (pure input mapping), `runner.rs` (the loop), `script.rs` (scripted
input), `device/console.rs` (VT and grabs), `device/input.rs` (evdev devices), `bin/oxide.rs`.

## Run it on old hardware

Build on a fast machine, copy one static binary over the LAN. Example for a 32-bit Atom/Celeron
netbook (tested on an i686 Eee PC with 989 MB RAM):

```
rustup target add i686-unknown-linux-musl
cargo build --release -p oxiterm-fb --features device --bin oxide --target i686-unknown-linux-musl
scp target/i686-unknown-linux-musl/release/oxide examples/demos/counter.thtml user@netbook:
```

On the netbook, **from the text console** (Ctrl+Alt+F2, log in; not over SSH, not inside X):

```
OXIDE_ALLOW_DEVICE=1 ./oxide run counter.thtml --device /dev/fb0 --really-write-device
```

Needs: read/write on `/dev/fb0` (group `video`), read access to `/dev/input/event*` (group
`input`: `adduser $USER input`, log in again). The page is the whole screen (as many cells as fit,
9.6 x 20 px each at `--scale 1`, centred); `--scale 2` doubles them. Keys: Tab / Shift+Tab move
the focus, Enter activates (the core's rule; Space reaches the page as a character), arrows, typing (`--keymap pl` adds the Polish AltGr letters).
Mouse, touchpad (relative or absolute) and touchscreens move a pointer the runner draws itself;
the left button clicks. **Esc or Ctrl+Q quits.** While running, the keyboard is grabbed: Ctrl+Alt+Fn
does not switch consoles. Other pages of the same directory are reachable by their links.

## Safety

* Without `--really-write-device` AND `OXIDE_ALLOW_DEVICE=1` it refuses to start (same guard as `oxifb fbdev`).
* The VT is switched to graphics mode (`KDSETMODE`) and keyboard and pointers are grabbed
  (`EVIOCGRAB`), so the shell's echo and the `gpm` cursor cannot draw over the picture.
* Everything is restored on normal exit, on SIGINT / SIGTERM / SIGHUP / SIGQUIT and in a panic
  hook, by one idempotent, lock-free function: text mode, the text cursor, the grabs released, and
  the keys that queued on the tty meanwhile discarded (without a grab, e.g. `--script` or
  `--no-grab` on a console, typed keys would otherwise reach the shell after exit and run). A
  second signal while the first is unanswered (a stuck loop) restores from the handler and exits. `SIGKILL` cannot be caught: if the console is left blank in graphics mode,
  log in over SSH and run `oxide restore-console --tty /dev/tty2` (the grabs die with the process,
  so typing it blind on the console also works).
* Touchpads: the pad's buttons click; tap-to-click is not implemented.
* Links only reach pages of the page's own directory (`../features.thtml`, absolute paths and
  symlinked pages do nothing).
* `--tty` / `restore-console --tty` accept only a Linux VT (a character device answering
  `KDGETMODE`); `--png` and the script's `snapshot` write regular files only (never `/dev/fb0`).
* An unplugged input device is dropped; the runner stops only when none is left.
* `--max-secs N` (also for `--script` runs) and SIGINT/SIGTERM end an unattended run within 100 ms; `--max-secs` makes an attended test end by itself.
* Only fbdev is implemented. The DRM dumb-buffer loop and sending actions to an App Server
  (later a Unix socket) are follow-ups; actions the core handles itself (`inc:` `dec:` `clear:` ...)
  work, others are dropped.

## Testing without hands

`--script FILE` feeds raw evdev records built from a script instead of reading devices (see the
header of `oxiterm-fb/src/script.rs`: `clickon +`, `key tab`, `type hi`, `wait 500`, `snapshot x.png`).
`--no-vt --no-grab` skips the console and the devices, so it works over SSH on `/dev/fb0` alone:

```
OXIDE_ALLOW_DEVICE=1 ./oxide run counter.thtml --device /dev/fb0 --really-write-device \
    --no-vt --no-grab --script steps.txt --realtime --hold-secs 10 --stats
```

`oxide run page.thtml --headless 1024x600 --script steps.txt --png out.png` needs no device at all.
CI runs the counter demo 0 -> 1 -> 2 -> 1 -> 0 through the whole chain in memory
(`oxiterm-fb/tests/runner_counter.rs`).

## Redraw policy

The page is rasterized only when the core produces a display list that differs from the last one
(hover over nothing costs nothing). A new picture is written as the band of rows that differ from
what is on the screen. The pointer is composited by the runner: moving it rewrites only the old and
new cursor rectangles (12 x 18 px). With nothing to do the loop blocks in `poll(2)` until the next
core timer, so an idle page uses no CPU.
