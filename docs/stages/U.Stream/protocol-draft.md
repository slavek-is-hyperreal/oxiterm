# Stream Media Packet (SMP), draft (owner 2026-12-01, decision O-26)

One generic, extensible way to move a continuous stream between the server and a client. Video is the first kind; the same packets later carry audio, server-rendered 3D (T1), camera feeds, game state of online games, telemetry, anything with a sequence of timed payloads. Status: draft, nothing implemented. Owner of the stage: [U.Stream](../../roadmap/oxiui.md#s-u-stream).

## Scope rule (owner 2026-12-01)

Build the envelope complete; implement only `video` + `image/jpeg` first, then `video/tiles` (owner 2026-12-01: old CPUs and weak panels first), then H.264 and 3D T1 (still video). `data` kind, `host:stream@1` and bidirectional streams only with the first real use case (a game or data demo), so their flags are designed against real needs. The envelope must not depend on WebSocket: real-time games may later move to WebTransport/QUIC (no head-of-line blocking).

## Principles

1. **Generic envelope, typed content.** The protocol only knows streams, packets, sequence numbers, timestamps, flags and flow control. What a payload means is the stream's **kind** and **codec**, named by strings from an append-only registry (`oxiterm-proto/registry/streams.txt`, same rule as the OxiScript reason codes: never renumber, reuse or change the meaning of an entry).
2. **Negotiated, never assumed.** A client announces which kinds and codecs it can handle. The server opens a stream only in a form the client accepted; otherwise the target node shows its fallback.
3. **Fallback is always defined.** A node bound to a stream has a text fallback (`alt` or a default `stream unsupported: <kind>`). Clients that cannot or may not show a stream render that text. Archaic levels A1-A5 always show the fallback for live video (owner: no ASCII-art live video); A0 terminals use Kitty/Sixel where available.
4. **Visual streams are painted by the client into its own surface** (canvas, GPU texture, framebuffer), inside the layout and z-order: never a DOM overlay. Non-visual streams (game state, telemetry) are not painted: they are delivered to OxiScript through `host:stream@1` (client-side in local mode, server-side otherwise).
5. **Bounded everything.** Per-stream and per-session byte rates, maximum payload size, maximum concurrent streams, drop-not-queue for droppable packets, credit-based flow control. A slow client loses frames, never server memory.
6. **Bidirectional.** The same DATA packet goes client to server for streams opened as `bidi` (game input, microphone later), under the same caps and only for kinds the operator enabled.
7. **The server decides** (O-25 rule): the client may ask for a kind, quality or pause; the server grants within operator policy. Sources (cameras, files, scenes) exist only if the operator configured them; a page or program refers to them by name, never by URL.

## Packets (opcode family `0x40`-`0x4F`; numbers provisional until the protocol bump)

All integers little-endian. Strings are `u8 len` + UTF-8 (ASCII for registry names).

| Op | Direction | Name | Body |
|---|---|---|---|
| `0x40` | C to S | STREAM_CAPS | list of `{kind, [codec], limits}` the client accepts (max size, max fps, max streams) |
| `0x41` | S to C | STREAM_OPEN | `stream_id:u32, kind, codec, target:u32 (node id, 0 = none/script), flags:u8 (bidi, droppable, ordered), params: TLV list (width, height, fps, sample rate, codec config bytes, label)` |
| `0x42` | both | STREAM_DATA | `stream_id:u32, seq:u32, ts_us:u64, flags:u8 (key, end_of_unit, fragment, droppable), len:u32, payload` |
| `0x43` | both | STREAM_CTRL | `stream_id:u32, op:u8, TLV` with ops: credit/ack, request_key, pause, resume, quality hint, reject(reason), seek (file sources) |
| `0x44` | S to C | STREAM_CLOSE | `stream_id:u32, reason:u8, text` |

Fragmentation: a unit larger than the transport limit is split into DATA packets with the `fragment` flag; the last one carries `end_of_unit`. Reassembly is capped by the negotiated max size; overflow closes the stream with an error, never grows memory.

## First registry entries

| kind | codec | meaning | first clients |
|---|---|---|---|
| `video` | `image/jpeg` | one JPEG per unit, each a key unit | all (browser canvas, native texture, ESP32 software decode, A0 Kitty/Sixel) |
| `video` | `video/tiles` | **second codec (owner 2026-12-01, for old CPUs and weak panels)**: the frame is a grid of tiles (16x16 by default, negotiated); a unit carries only the tiles that changed since the previous unit, each tile raw in the client's pixel format (RGB565 for ESP32 panels, so a tile goes straight to the display memory with no decode; RGB888/RGBA otherwise) or, only when smaller, palette + RLE (VNC TRLE-style, no zlib); a `MOVE` record copies a rectangle within the frame (scrolling, moving windows and objects cost bytes, not pixels); a key unit holds every tile (start, new viewer, after loss); per-tile JPEG allowed for tiles of natural images (VNC "tight"-style). The server keeps the previous frame anyway and diffs it. Wins for UI, canvas, 2D games, terminals and cameras with a static background; JPEG stays better for noisy full-motion video; the choice is per client and may be per tile | ESP32 panel, old PCs, framebuffer clients, browsers (canvas `putImageData`) |
| `video` | `video/h264` | Annex B access units, key flag on IDR | browsers via WebCodecs, native; later, measured first |
| `data` | `application/cbor` | opaque CBOR messages for scripts (game state etc.) | OxiScript `host:stream@1` |
| `scene2d` | (idea) | console-style 2D: a tile set and sprite sheet sent once, then per unit only the tile map indices and sprite positions, flips and palettes; the client composes (NES/SNES model); for OxiScript games on weak panels. Not in the first slices | later |

## OxiScript

`host:media@1` controls visual sources (open a configured source into a node, play/pause/seek/rate, events). `host:stream@1` sends and receives `data`-kind messages. Both come in through `main` like every capability and must be listed in `needs`.

## Gate (summary; full gate in the stage)

Golden per client of the same JPEG stream, z-order test, two viewers share one encode, slow-client backpressure, unknown kind shows the fallback, fuzzing of every packet parser and of the JPEG decoder on the device, BAD ACTOR (Opus) on caps, fragmentation and bidi.
