# Stages 5.3 and 5.4: native window (thin client), native input and HiDPI

Status: merged 2026-12-01 (f0025f6). Crate `oxiterm-gui`; changes in `oxiterm-gpu` are additive.

## What was built

* `oxiterm-gpu`: `GpuSink::new_with_format` / `try_new_with_format` (pipelines and `render_into_view`
  validation follow the configured format; `Rgba8Unorm` default, `Bgra8Unorm` for swapchains, `*Srgb`
  refused because the shaders write sRGB bytes; BGRA readback is swizzled), `GpuContext::new_for_surface`
  (adapter chosen with `compatible_surface`), `cell_px_for_scale`. No existing signature changed (8.3c).
* `oxiterm-gui`: `proto` (wire messages byte-identical to `oxiterm-server/assets/index.html` `?gui=1`:
  `0x12 0x0b`, `0x10`, `0x11`, app-token APC, `0x31`, `0x01` keys, `0x03` pointer, `0x04` text commit;
  `0x36` zlib with a 32 MiB inflate cap), `input` (pointer/wheel/key mapping, same throttles as the
  browser: 16 ms move, 50 ms wheel, 0.05 cell step), `net` (tungstenite thread, `ws://` and `wss://` via
  rustls), `client` (grid from window size and scale, handshake, resize), `app` (winit window, wgpu
  surface, `GpuSink` painter), binary `oxiterm-gui --connect ws://host:port [--page P]`.
* DPI: winit reports physical pixels. Pointer position is divided **once** by the cell size in physical
  pixels (`cell_px_for_scale(scale_factor)`), giving the same reference-cell unit as the layout; the grid
  is `floor(phys / cell)`. A scale change rebuilds the sink and sends a new `0x10`.
* Hover: pointer moves without a button are sent as button 5, action 2 (as in the web client); leaving the
  window sends `(-1,-1)`.

## Tests

* `cargo test -p oxiterm-gui --lib --test live_server -- --test-threads=1`: protocol/input unit tests and a
  live in-process server on a free port; counter trace (`+ + - clear`) at scales 1.0 and 1.5, clicks on the
  right nodes, Tab/hover/wheel, resize and DPI change on a live connection, oxiterm-reader start page
  (click the URL field, type).
* `scripts/gui-test.sh`: real binary, real winit window, real wgpu swapchain under `xvfb-run` (1280x800x24,
  `WAYLAND_DISPLAY` unset, lavapipe), real X11 input through xdotool, screenshot compared with a headless
  `GpuSink` render of the same list (0.000 % differing pixels at both scales).
* `oxiterm-gpu/tests/swapchain_format.rs`: BGRA sink equals RGBA sink after readback.

## Measurements (O-6)

Machine: 4 cores, Mesa 25.2.8, lavapipe (software Vulkan) under Xvfb. Release build.

| What | Value |
|---|---|
| Minimal winit + wgpu window (`examples/minimal_window.rs`, clears the swapchain), first frame | 60 ms |
| ...RSS at first frame / 1.5 s later | 80.9 MB / 84.1 MB |
| `oxiterm-gui` counter demo (release test build), first frame with content | 169-663 ms |
| ...RSS at first frame | 105-107 MB |

These numbers include lavapipe's LLVM JIT and the shader cache, so they are an upper bound; a hardware
driver (R7 / RADV, Pi V3D) loads different libraries and is not measured here. The O-6 target of
15-25 MB is **not met** on the software driver. **Pi 4/5 limits are not measurable on this machine**
(5.7). Wasm size of wgpu belongs to U.WebGPU.

## Licence gate

`deny.toml` allows MIT, Apache-2.0 (with LLVM exception), BSD-2/3, ISC, Zlib, Unicode-3.0 globally.
Everything else is a `crate =`-scoped exception, so a new licence is a conscious decision:

* MPL-2.0 (owner decision 2026-12-01: file-level copyleft, does not reach the project) only for
  `cssparser`, `cssparser-macros`, `dtoa-short`, `selectors` (the `scraper` stack of
  `apps/oxiterm-reader`; not in the `oxiterm-gui` tree);
* CDLA-Permissive-2.0 for `webpki-roots` (not in the GUI tree: the GUI uses the platform roots),
  NCSA for `libfuzzer-sys` (reached through `image -> ravif -> rav1e`), CC0-1.0 for `notify`. All
  permissive; they go beyond the MPL decision, so the owner should acknowledge them.

The GUI tree has no GPL, LGPL, AGPL or MPL crate (`self_cell` and `r-efi` are dual-licensed with a
permissive option). CI job `licences` runs `cargo deny check licenses`.

## Hardening after the BAD ACTOR round (2026-12-01)

See `bad-actor-2026-12-01.md` (fix table at the end).

* TLS: `tungstenite 0.24` + `rustls 0.23` (ring provider installed explicitly, platform roots), no
  rustls 0.22 / webpki 0.102 in the lock. `oxiterm-server` stays on `tokio-tungstenite 0.21` (no TLS
  there); it is a different crate and a different version.
* Transport: connect runs on a connect thread (never the window thread): 8 s TCP connect timeout and an 8 s read timeout per read during TLS and the upgrade, writes time out after
  5 s, the outgoing queue holds 256 messages, WebSocket messages are capped at 32 MiB. One "latest
  frame" slot, wakes coalesced.
* Decoder limits (shared with the browser wasm client): 200 000 items, 400 000 cells, 400 000 glyphs,
  200 000 path commands per list.
* App token: bound to the origin (`OXITERM_APP_TOKEN_ORIGIN`, or loopback when unset), never sent over
  `ws://` to a non-loopback host; `0x35` tokens are stored per origin in
  `$OXITERM_GUI_TOKEN_FILE` (default `~/.config/oxiterm/gui-tokens`, mode 0600).
* Input: a release outside the window and `Focused(false)` release the held button; back/forward are
  not sent.

## Open

* Window run on the real display / R7 260X was started once and killed by the lead; a rerun was blocked by
  the permission layer in this session. No R7 result exists yet.
* The owner screenshot showed the server's scroll indicator ("PgDn line 1/3") and a page narrower than the
  window. The counter page is fixed `width: 80`, so it does not fill a wider window (same in the browser:
  the server centres it). The indicator appears when the grid is shorter than the page height, which means
  the window had fewer than 24 rows (a tiling window manager can shrink the 900x560 request); the test
  windows (25-28 rows) never show it. Not reproduced here.
