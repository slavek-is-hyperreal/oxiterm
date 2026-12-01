# Simple 3D on weak clients: 2D transforms coordinated by the server

Research note, 2026-12-01. Status: research and proposal, nothing is implemented. Question from the owner: how to show rough, **not realistic** 3D (a smart-home house is only the first example) on weak clients while streaming as little as possible, looking at how it was done in the past with kilobytes of memory, and at "paradoxically" using **2D transformations of objects coordinated by the server** to give a 3D impression. Added brief: the result should be **beautiful and frugal**, not ugly-cheap. Scope: simple 3D in OxiUI in general (dashboards, floor plans, maps, product viewers, simple games, charts, logos, transitions); the house is one worked example.

Convention: **[S]** = backed by a linked source. **[E]** = estimate or hypothesis of this note, to be measured. History claims with no link are marked "background, unsourced".

## Terms (plain language)

| Term | Meaning |
|---|---|
| Sprite | a small picture drawn on top of a background and moved around |
| Atlas (sprite sheet) | one big image holding many sprites; objects refer to rectangles of it |
| Blit | copy a block of pixels from one memory area to another (often with a rule such as "skip transparent") |
| Dirty rectangle | the screen area that changed and must be redrawn; everything else is left alone |
| RGB565 | 16 bits per pixel: 5 red, 6 green, 5 blue; what the LCD panel reads |
| Indexed colour / palette (lookup table) | each pixel stores a number 0-255; a table of up to 256 colours turns the number into a real colour |
| SRAM / PSRAM | the chip's fast internal memory (512 KB) / the slower external 8 MB memory on the board |
| DMA | a hardware helper that moves memory without the CPU; here it feeds the LCD |
| Scan-out | the LCD hardware continuously reading the whole frame buffer, about 60 times a second |
| Frame buffer | the memory area holding the picture currently shown |
| Double buffering, vsync, tearing | draw into a hidden buffer and swap at the display's refresh signal (vsync); drawing into the visible one shows half-old, half-new frames (tearing) |
| Z-order, painter's algorithm | the order objects are drawn in; draw far ones first, near ones over them, like painting |
| Affine transform | rotate, scale and skew described by a 2x3 matrix of numbers |
| Billboard | a flat image that always faces the viewer, standing in for a 3D object |
| Isometric / dimetric | a fixed oblique view of a scene with no perspective shrinking; dimetric 2:1 is the common game variant |
| HDMA | SNES feature that changes hardware registers on every screen line, enabling per-line effects |
| LOD | level of detail: a simpler model for weaker clients |

## 1. Summary

1. Almost every historical trick for cheap 3D is the same idea: **do the 3D maths once, offline or on a stronger machine, and make the player's machine only move, scale, recolour and order flat images.** Pre-rendered isometric sprites, 8-direction unit sheets, Mode 7, sprite scaling and palette cycling all follow it.
2. For a weak OxiUI client the server plays the role of the artist's workstation and the game designer at once. It sends a few **atlases** (sheets of images) once, then tiny **object records** (id, which image, where, which layer, optional 2x3 matrix, tint). The client only does "sort by depth, blit, optionally transform, optionally tint".
3. The hard limit on the ESP32-S3 panel is not CPU but **PSRAM bandwidth**: one RGB565 800x480 frame is 768,000 bytes, scan-out at 60 Hz alone reads about 46 MB/s [E, arithmetic], and measured PSRAM copy rates are roughly 22-84 MB/s [S, forum measurements, section 3]. So the design must **touch few pixels per change**: dirty rectangles, palette (lookup table) tricks instead of per-pixel maths, hard cuts instead of full-screen crossfades, axis-aligned scaling instead of free rotation.
4. Proposed general OxiUI capability: a small primitive set (**layers, z-sorted sprites, optional affine transform, tint/palette, atlases, camera-angle sets**) serving many use cases (house, dashboard, product turntable, isometric charts, simple games, page transitions). It maps onto the planned `scene2d` kind and is "tier 2, sprite variant", best combined with the polygon variant of 9.1 (section 8).
5. The same primitives also pay off on strong machines: tiny memory and instant start compared to an Electron/three.js app (section 11).
6. Recommended first slice: **a palette-based, dirty-rectangle sprite compositor shared by server and client** (one `no_std` Rust crate), proven first on the house plan with 4 camera angles, light toggles by palette swap, and the `video/tiles` fallback produced by the same code. Measure on the real board after 2026-12-10 (section 12).

## 2. What exists in the repository (checked 2026-12-01)

| Item | What it says | Source |
|---|---|---|
| Stream Media Packet (O-26) | One generic envelope (opcodes `0x40`-`0x4F`: caps, open, data, ctrl, close), kinds and codecs from an append-only registry, negotiated per client, bounded, droppable packets. First codec `image/jpeg`. A new kind needs a real use case. | `docs/stages/U.Stream/protocol-draft.md`, O-26 in `docs/roadmap/oxiui.md` |
| Codec order, stage U.Stream | JPEG first, then **`video/tiles`** (only changed tiles, raw in the panel's pixel format such as RGB565, optional palette + RLE, a move-rectangle record, VNC-style), then H.264, then a console-style **`scene2d`** kind (tile set and sprites once, then indices and positions) "later with Phase 9, next to T3". | U.Stream section of `docs/roadmap/oxiui.md` on the `main` branch |
| O-29 | One pixel-surface node for canvas, video, cameras, T1 3D and GPU drawing; frames travel as Stream Media Packets; fallback chain GPU/browser, then half-blocks in terminals, then `alt` text on archaic levels. | O-29 in `docs/roadmap/oxiui.md` on `main` |
| 3D tiers (Phase 9) | T1 server renders pixels; T2 (9.1) server projects a model into ordinary 2D `Path`/`Text` display-list items (flat shading, picking as `event-htmx`); T3 (9.2) mesh once plus a camera matrix per frame. | 9.1, 9.2 in `docs/roadmap/oxiui.md`; section 4 of `docs/iot-screens.md` |
| `iot-screens.md` estimates | 300-500 visible polygons is a few KB per frame; a light turning on is "one polygon's colour change"; the ESP32-S3 has no 3D GPU. | `docs/iot-screens.md` section 4 |

Note: O-29 and the `video/tiles`/`scene2d` lines live on `main`, not on every worktree branch (this branch predates them). Neither `scene2d` nor `video/tiles` has a written format yet; section 7 proposes one.

## 3. Hardware budget of the target panel

Board: ESP32-S3 4.3" 800x480, N16R8 (16 MB flash, 8 MB PSRAM, 512 KB SRAM, 2 cores at 240 MHz, no GPU, no 2D accelerator; RGB565 LCD), as given in the task. (The 2D "PPA" accelerator is an ESP32-P4 feature, not on the S3; background, unsourced.)

| Quantity | Value | Basis |
|---|---|---|
| One RGB565 frame, 800x480x2 B | 768,000 B (about 750 KB) | [E] arithmetic |
| Two frame buffers | about 1.5 MB of the 8 MB PSRAM | [E] arithmetic |
| One 8-bit indexed frame | 384,000 B | [E] arithmetic |
| Scan-out read at 60 Hz | about 46 MB/s (more with blanking) | [E] arithmetic |
| PSRAM with CPU and LCD DMA both active | "the bandwidth is shared between them, meaning EDMA and the CPU each get half" | [S] [ESP-IDF RGB LCD docs](https://docs.espressif.com/projects/esp-idf/en/stable/esp32s3/api-reference/peripherals/lcd/rgb_lcd.html) |
| High pixel clock | "might cause LCD peripheral starvation, leading to display corruption"; flash on the same SPI bus shares bandwidth and can also corrupt the display | [S] same page |
| Bounce-buffer mode | frame in PSRAM, a few lines in internal RAM copied by an interrupt; higher pixel clock but "a significant increase in CPU usage" | [S] same page |
| Tearing | "the simplest method is to use two screen-sized frame buffers"; `num_fbs` up to 3; `on_vsync` callback | [S] same page |
| Measured memcpy (octal PSRAM, community thread) | internal-to-internal 364 MB/s, internal-to-PSRAM 56.7, PSRAM-to-internal 38.7, PSRAM-to-PSRAM 22.4 MB/s; another poster saw about 84 MB/s at best beyond cache size; theoretical 160 MB/s | [S, anecdotal] [esp32.com thread](https://esp32.com/viewtopic.php?p=95520), [second thread](https://esp32.com/viewtopic.php?p=112413) |
| LVGL on ESP32-S3 | 800x480 RGB LCD board: average/weighted FPS from 21/32 up to 35/34 depending on settings. These are **whole-UI benchmark scores**, not blit throughput | [S] [esp-bsp performance notes (fork copy)](https://github.com/Lzw655/esp-bsp/blob/master/components/esp_lvgl_port/docs/performance.md) |

Consequences [E, derived from the rows above]:

- A **full-screen** recompose (read sources, write 768 KB) at a realistic 20-50 MB/s takes roughly 15-40 ms: about 15-30 fps at best, less while the LCD also reads. Full-screen effects (crossfade between angles, full-screen affine) are the worst case.
- A **dirty rectangle** of 10 percent of the screen (about 77 KB) costs about 2-4 ms to write. A light toggle or a moving sprite fits at 30-60 fps.
- Internal SRAM is 5-15 times faster than PSRAM, but a whole frame does not fit. Small tiles or a band of lines fit: compose a band in SRAM, copy it out. Worth measuring.

## 4. How it was done: techniques, budgets, trade-offs

"Client stores" = what must be resident. Facts with a link come from the cited pages.

| Technique | Client stores | Per-frame change | CPU cost | Looks like | What breaks |
|---|---|---|---|---|---|
| **Isometric / dimetric projection with z-sorted sprites** (Knight Lore 1984, Zaxxon 1981, SimCity 2000, Diablo). The common 2:1 pixel ratio is "dimetric", about 26.565 degrees; Fallout is classed trimetric and Ultima Online oblique [S: [Wikipedia, isometric graphics](https://en.wikipedia.org/wiki/Isometric_video_game_graphics)]. Filmation = masked sprites that overlap without clashing [S: [Wikipedia, Filmation](https://en.wikipedia.org/wiki/Filmation_(game_engine))] | tile and object sprites, once | object positions, sprite index | sort by depth, then blit; cost ~ covered pixels | solid toy diorama | **depth sorting**: tall or overlapping objects have no perfect order; usual fixes: split tall sprites, sort by the base [S: community, [Tiled forum](https://discourse.mapeditor.org/t/isometric-depth-sorting/736)] |
| **Pre-rendered sprites in N directions** (Wolfenstein 3D enemies hand-drawn at 8 angles [S: [Wikipedia](https://en.wikipedia.org/wiki/Wolfenstein_3D)]; Fallout 2 critters 6 facings, Fallout Tactics 8 [S: [FRM format](https://falloutmods.fandom.com/wiki/FRM_File_Format), [thread](https://nma-fallout.com/threads/fot-frms-8-directional.190966)]) | N images per object | which of N | one blit | best-looking 3D per byte, rendered once with a slow tool | memory grows with N x frames; snapping between angles; pre-rendered art "may need re-rendering for new resolutions" [S: isometric page] |
| **Pre-rendered stills** (Myst: about 2,500 frames, 8-bit PICT, a still shrunk from about 500 KB to about 80 KB, crossfade between frames, built in HyperCard [S: [Wikipedia, Myst](https://en.wikipedia.org/wiki/Myst)]) | all stills | which still | one decode/blit | photographic, cheap CPU | no free camera; storage-heavy |
| **SNES Mode 7**: one layer with an affine (matrix) transform, six parameters (a, b, c, d, x0, y0) in 16-bit fixed point, no interpolation; the matrix can change **per scanline** to fake a perspective ground [S: [Wikipedia, Mode 7](https://en.wikipedia.org/wiki/Mode_7), [SNESdev wiki](https://snes.nesdev.org/wiki/Mode_7_transform)] | one texture map | camera x, y, angle, height | a multiply-add per pixel step; free in hardware | race tracks, world maps | one layer only; blocky when zoomed; objects need billboards |
| **Sprite scaling / Super Scaler** (Hang-On, Space Harrier, OutRun): same bitmap scaled by distance; the X Board shows 256 sprites at 60 fps [S: [Wikipedia, Sega Super Scaler](https://en.wikipedia.org/wiki/Sega_Super_Scaler), [Wikipedia, 2.5D](https://en.wikipedia.org/wiki/2.5D)]. The designer said scenes "were always 3D from the beginning", calculated in 3D and converted back to 2D [S: [Wikipedia, Space Harrier](https://en.wikipedia.org/wiki/Space_Harrier)] | one bitmap per object kind | position and scale | scaling in hardware | bright toy 3D with no 3D model | blocky or blurry when big; no rotation |
| **Raycasting** (Wolfenstein 3D): flat single-level grid, all walls the same height, a ray per screen column, sprites for objects [S: [Wikipedia](https://en.wikipedia.org/wiki/Wolfenstein_3D); details: [Game Engine Black Book](https://fabiensanglard.net/gebbwolf3d)] | wall textures, map, sprites | player pose | one column scale per column (800 here) | corridors | no slopes or varying heights; heavy inner loop |
| **Parallax layers**: "layers of sprites are made to move independently of each other", from the multiplane camera [S: [Wikipedia, 2.5D](https://en.wikipedia.org/wiki/2.5D)] | N layer images | one scroll offset per layer | N blits | cheap depth feel | needs layered art; small camera moves only |
| **Billboards / impostors**: a flat image standing in for a 3D object (OutRun's palms are one scaled bitmap [S: 2.5D page]) | one image | position, scale | one scaled blit | trees, devices | flat from above |
| **Flat-shaded polygons, painter's algorithm** (Elite: wire-frame with hidden-line removal in tiny memory, planets from a seed instead of stored data [S: [Wikipedia, Elite](https://en.wikipedia.org/wiki/Elite_(video_game))]; Star Fox: custom Super FX chip, first Nintendo polygon game [S: [Wikipedia](https://en.wikipedia.org/wiki/Star_Fox_(1993_video_game))]) | few vertices and faces | vertices | transform per vertex + fill | stylised, crisp | sorting errors for intersecting faces; no textures |
| **PS1 affine texture mapping**: no perspective-correct interpolation, so textures "dance and warp"; fixed-point maths with no float, no sub-pixel precision [S: [libretro PGXP article](https://www.libretro.com/index.php/mednafenbeetle-psx-pgxp-arrives/?amp=1)] | textures, meshes | vertices | cheap per pixel | the "PS1 look" | warping; with server-side projection we can subdivide or bake textures into sprites |
| **Procedural content / size-coding** (.kkrieger: a 3D shooter in about 95-102 KB; textures stored as creation history and generated at load [S: [Wikipedia](https://en.wikipedia.org/wiki/.kkrieger)]) | generator code | none | generation at load | surprisingly rich | long load; "send a recipe, not pixels" still applies to gradients, noise, hatching |
| **Vector displays** | vertex lists | vertices | draw lines | glowing wireframes | not applicable to an RGB LCD (background, unsourced) |

Background, unsourced: Knight Lore's exact memory layout, Habbo Hotel's renderer internals (I found no primary source; it used the common isometric z-sort approach) and SimCity 2000 tile sizes are not relied upon.

The common pattern: **store flat images, send small numbers, let a cheap loop do depth order, scaling or recolouring.**

## 5. Beautiful and frugal: the cheap-but-pretty toolbox (owner brief)

The goal is not "ugly because cheap" but SNES-era and demoscene craft: few, deliberate, high-quality assets reused many times, with colour doing the work polygons cannot.

| Tool | What it is | Cost on an ESP32-S3-class client [E] | Fit with RGB565 vs 8-bit indexed | Examples |
|---|---|---|---|---|
| **Indexed colour with a good palette** | each pixel stores an index into a table of up to 256 colours; "reduces processing, transfer bandwidth, RAM, and storage use" [S: [Wikipedia, palette](https://en.wikipedia.org/wiki/Palette_(computing))] | atlas is half the size of RGB565; the table (512 B) sits in internal SRAM; one lookup per pixel | the LCD wants RGB565, so the **frame buffer stays RGB565** and the lookup happens at blit time; atlases stay 8-bit | GIF; Ferrari's backgrounds |
| **Palette swap** (day/night, light on/off, alarm red, highlight) | change the table, not the pixels | writing 512 B, then re-blit the affected objects | needs indexed sprites; with RGB565-only atlases it costs per-pixel maths | Ferrari made "different times of day just by changing the palette colors" on a fixed index map [S: [GDC talk](https://gdcvault.com/play/1023586/8-Bit-8-Bitish-Graphics), summary [Wikipedia, colour cycling](https://www.wikiwand.com/en/articles/Color-cycling)] |
| **Palette (colour) cycling** | rotate a range of palette entries each frame: water, fire, neon, flicker, clouds | rewrite a few entries and redraw only the **affected** pixels (free on 1990s hardware palettes; on RGB565 it is a re-blit of those objects) | best on an 8-bit frame buffer; on RGB565 limit to small animated objects (water strip, indicator lamp) | [Canvas Cycle demo](https://experiments.withgoogle.com/canvas-cycle); works best "where there is little camera movement" [S: same sources] |
| **Ordered dithering (Bayer)** | fixed threshold pattern fakes extra colours or gradients | "operates on single pixels and has no conditional statements", "very fast", stable in animation, compresses better [S: [Wikipedia](https://en.wikipedia.org/wiki/Ordered_dithering)] | apply **offline on the server** when building atlases and baked gradients; zero runtime cost | dithered skies and soft shadows |
| **Error-diffusion dithering (Floyd-Steinberg)** | pushes rounding error to neighbours | offline cost only; ordered dithering is "less prone to jitter" than error diffusion [S: same page] | static atlases only, never animated frames | photos reduced to 64 colours |
| **SNES colour math** | add or subtract a second layer or a "fixed colour" to the main picture, optionally halved: transparency, glow, fog, darkening; with HDMA the fixed colour changes per scanline for sky/horizon gradients [S: [SNESdev colour math](https://snes.nesdev.org/wiki/Color_math), [HDMA gradient example](https://k0b3n4irb.github.io/opensnes/examples_graphics_effects_gradient_colors.html)] | packed RGB565 add/half on a dirty rect: roughly 2-4 times a plain copy (hypothesis, section 5.1) | RGB565 frame buffer is simplest; an 8-bit indexed frame can blend only through a precomputed 256x256 table (64 KB per blend mode, one lookup per pixel; the way indexed-colour engines did translucency, background, unsourced) | glow, light cone, fog |
| **Per-scanline gradients** | background colour as a function of the row | server sends 2-3 colours, client fills rows (a recipe, not pixels) | either | same HDMA example |
| **Parallax layers** | section 4 | one blit per layer on scroll | RGB565 | many SNES backgrounds |
| **Light as tint or additive sprite** | a lamp is a pre-rendered soft glow sprite added on top, not a lighting calculation | one additive blit of about 64x64 (4 KB at 8-bit) | glow sprite 8-bit with an "intensity" palette, added into RGB565 | lamp glow, light cone on a floor |
| **Outlines and soft shadows as sprites** | baked into the atlas (outline ring; blurred dark ellipse under each object) | one extra blit per object, or merged into the object's own sprite | a "shadow" palette index darkens by half-blend; true alpha needs 1 extra byte per pixel | any isometric game |
| **Texture atlases reused across objects** | one big sheet, objects reference rectangles; tint/palette makes variants (one sofa, five colours) | cache-friendly; no per-object allocation, so no fragmentation | indexed atlas + swappable palette = colour variants for free | sprite sheets everywhere |
| **Consistent art direction** | one projection, one light direction, one outline rule, one palette family | zero runtime cost, large visual payoff | n/a | section 9 |

Rule of thumb [E]: **spend bytes on a few well-drawn reused sprites and a good palette, not on many polygons or full-screen effects.** Textures on 2D objects are fine: the atlas is the texture; at 8-bit a full 800x480 backdrop is 384 KB, small against 8 MB of PSRAM.

### 5.0 A fork to settle first: RGB565 frame buffer or 8-bit indexed frame buffer

The ESP-IDF driver has a "Bounce Buffer Only" mode in which "the user supplies a callback function that is responsible for filling the bounce buffers" [S: [ESP-IDF RGB LCD docs](https://docs.espressif.com/projects/esp-idf/en/stable/esp32s3/api-reference/peripherals/lcd/rgb_lcd.html)]. That makes a third option possible [E, hypothesis]: keep the whole frame as **8-bit indexed (384 KB)** and let the callback expand it through the palette a few lines at a time. It would bring back the SNES/VGA hardware palette: a whole-screen palette swap or colour cycle takes effect on the next refresh with no redraw, and scan-out reads from PSRAM halve (about 23 MB/s at 60 Hz). The price: about 23 million table lookups per second inside an interrupt (a large share of one core, estimate), a callback that is too slow shifts the screen [S: same page], and true additive glow then needs blend tables. Whether the first slice uses RGB565 or 8-bit frame buffers is decided by measurement #1 in section 12.

### 5.1 Colour-math cost note

For packed RGB565 blending the usual trick is to mask channels and add with saturation using a handful of integer operations on 32-bit words (two pixels at once). Per pixel that is roughly 2-4 times a copy [E, hypothesis, to be measured]. A 64x64 glow (4,096 px) is then on the order of 0.1-0.3 ms [E], so a handful of lamps per frame are cheap.

## 6. Generic capability: use cases (the house is one)

The same primitives serve all of these (server = 3D thinking, client = composing).

| Use case | Projection / technique | Sent once | Per update | Notes |
|---|---|---|---|---|
| **A. Smart-home house** (worked example) | 2:1 dimetric, a layer group per floor, 4 pre-rendered camera angles | floor, wall, furniture, device sprites per angle; glow sprites; day and night palettes | light on/off (palette swap or glow visibility), door open (sprite index), device state colour (tint), exploded floors (layer offset), room highlight; angle switch | cutaway = hide upper-floor sprites; the server hit-tests taps |
| **B. Dashboard with 3D-looking widgets and charts** | oblique or isometric extrusion: bar = light top + darker side + shadow; pie wedges as skewed ellipse segments | cap, side and shadow sprites in one palette family; grid | bar heights (an integer each; client stacks side-wall slices), colours | **bars need no real 3D**: 3 skewed polygons per bar; fits the 9.1 polygon variant even better than sprites |
| **C. Maps and terrain** | Mode-7-style ground: one big texture + per-scanline scale/offset; billboards for markers | map texture (indexed), marker sprites | camera x, y, heading, height | needs per-pixel sampling of a big source: the heaviest item; render the plane in a smaller window (e.g. 400x240) and pixel-double [E] |
| **D. Product / object viewer** | turntable from N pre-rendered angles (24-36), palette swaps for colourways | N sprites in an atlas (200x200 at 8-bit is 40 KB; 36 angles about 1.4 MB) [E] | angle index (1 byte), zoom | drag gesture maps to angle index; no rotation maths on the client |
| **E. Simple games** (isometric, racing, raycast corridor) | z-sorted isometric sprites; Super-Scaler-style scaled sprites and a road of per-scanline segments; raycaster with column scaling | tile and sprite atlases | entity lists; for racers a distance-sorted list with scale each; for raycast the server can send **wall column lists** instead of the map | racing and raycast are scanline/column loops; add as specialised layer types only when a real game appears (O-26 scope rule) |
| **F. Rotating logo / icon** | N pre-rendered frames, or an affine 2x3 matrix on a small sprite | one sprite or N frames | angle | small sprites only; free affine on large areas is the expensive case |
| **G. Transitions (page flip, cube turn)** | cut the screen into vertical strips, scale each strip's height (fake perspective) and skew | the two page snapshots (already in memory) | one scale/offset per strip, 20-100 strips | whole-screen, PSRAM-heavy: about 10-20 fps [E]; short (200-300 ms) effect, or a hard cut/wipe on the weakest clients |

## 7. Protocol proposal

### 7.1 Place in the envelope

Use the Stream Media Packet envelope unchanged. Proposal (provisional names; per the O-26 scope rule the registry entry is added together with the first real use, e.g. the house or a dashboard):

| Field | Value |
|---|---|
| `kind` | `scene` (a visual stream painted into a node, as O-29 describes) |
| `codec` | `scene2d/v1` |
| STREAM_OPEN params | node width and height, `max_atlas_bytes`, `max_objects`, `palette_mode` (`rgb565`, `index8`), `angles` (number of camera sets) |
| STREAM_CAPS (client to server) | accepts `scene2d/v1`; free PSRAM for atlases; max objects (e.g. 256); affine support (`none`, `scale`, `affine2x3`); blend modes; max layers |

The envelope does not know what a unit contains; `scene2d/v1` units are lists of **records**. The DATA header is about 21 bytes (4 + 4 + 8 + 1 + 4 for stream id, sequence, timestamp, flags, length; [E] computed from the draft table), so updates should be **batched into one unit**.

### 7.2 Records (little-endian, small integer ids)

Sent **once** (and again after reconnect or on a key unit):

| Record | Fields | Size |
|---|---|---|
| ATLAS | `atlas_id:u8`, `angle:u8`, `format:u8` (index8 / rgb565 / index4), `w,h:u16`, then deflate or RLE bytes, chunked with the fragment flag | about 8 B header + data |
| PALETTE | `pal_id:u8`, up to 256 x `u16` RGB565 | up to 512 B |
| SPRITE_DEF | `sprite_id:u16`, `atlas:u8`, `x,y,w,h:u16`, `anchor_x,anchor_y:i16` | 13 B |
| OBJECT_DEF | `obj_id:u16`, `sprite_id:u16`, `x,y:i16`, `layer:u8`, `zkey:i16`, `flags:u8`, `pal:u8` | 13 B |
| LABEL | `obj_id:u16`, UTF-8 name and state text (for fallbacks and accessibility) | 4-40 B |
| ANGLE_MAP | per angle, sprite id per object | 2 B per object per angle |

Sent **per change** (each item `op:u8, obj_id:u16, payload`):

| Op | Payload | Bytes per item |
|---|---|---|
| SET_SPRITE | `sprite_id:u16` | 5 |
| SET_POS | `x,y:i16` | 7 |
| SET_VISIBLE | `u8` | 4 |
| SET_PALETTE (object or global) | `pal_id:u8` | 4 |
| SET_TINT | `rgb565:u16`, `mode:u8` (multiply / add / half) | 6 |
| SET_ZKEY | `i16` | 5 |
| SET_MATRIX | 2x3 `i16`, 8.8 fixed point | 15 |
| SET_ANGLE | `angle_id:u8`, switches the sprite set of all objects | 2 |
| HIT (client to server) | tap `x,y:u16`; the server hit-tests (as 9.1 does with `event-htmx`) | 6 + 21 header |

Byte estimates [E]: light toggle = one SET_PALETTE or SET_VISIBLE in one DATA unit, about 25 B. Door opening (SET_SPRITE) about 26 B. Heating colour on 6 rooms about 21 + 6 x 6 = 57 B. Angle switch with the atlas resident about 23 B; otherwise an atlas transfer. Turntable drag: one SET_SPRITE per frame, about 26 B; at 30 updates/s under 1 KB/s. A house of 80 objects: OBJECT_DEFs about 1 KB, SPRITE_DEFs about 1 KB; atlases dominate.

Atlas size and transfer [E]: a house might need 2-3 MB per angle at 8-bit before compression; with deflate-class compression, flat art may shrink 5-10 times (hypothesis), so roughly 200-600 KB per angle. At a realistic 1-2 MB/s over Wi-Fi that is a few seconds once, cached per client. PSRAM budget: framebuffers 1.5 MB (double RGB565); leave 1-2 MB for the OS and Wi-Fi; about 4-5 MB for atlases; load other angles lazily and evict whole atlases (one arena, no per-object `malloc`).

### 7.3 What the client does

1. Keep a fixed object table (no growth).
2. On records, mark **dirty rectangles** (old and new bounds).
3. For each dirty rect: redraw background, then objects intersecting it sorted by (layer, zkey), each as a blit from the 8-bit atlas through the palette (plus tint or matrix if set).
4. Swap buffers on vsync (or copy the dirty rect in the blanking window, see risks).
5. On touch send HIT; the client needs no geometry.
6. If it cannot compose (no affine, too little RAM), the server uses a fallback.

### 7.4 One shared compositor

Write the composing core (blit, z-sort, palette, tint, dirty rects) as one `no_std` Rust crate used by the ESP32 client, by the server (to render the same scene into a bitmap for the `video/tiles` fallback) and by golden-image tests, so board, browser and server produce identical frames. It is first-party code, so there is no licence question.

### 7.5 Fallbacks (same node, different path)

| Client | Gets |
|---|---|
| Can compose `scene2d/v1` | the records above |
| Cannot compose but can paint tiles | **`video/tiles`**: the server composes and sends only changed tiles in RGB565; a light toggle costs the bytes of the changed tiles (a 100x100 region is 20 KB raw, less with RLE) [E] |
| Browser / GPU | the same crate compiled to WASM on a canvas, or 9.1 vector items |
| Terminal | half-blocks rendering of the composed bitmap (O-29 chain) |
| Archaic levels A1-A5 | the **LABEL** records: "Kitchen: light on", from the same object list (no ASCII art, as O-26 requires) |

## 8. Mapping onto the tiers

**Is this "T2 done right"?** Partly. 9.1 sends projected vector items (`Path`/`Text`): crisp, resolution-independent, flat shading, no textures. The sprite design is a **different variant of the same idea** (server does 3D to 2D, client composes):

| | 9.1 vector polygons | sprite/atlas (`scene2d`) |
|---|---|---|
| Client work | fill polygons; cost ~ covered pixels | blit images; cost ~ covered pixels, simpler inner loop |
| Look | flat, crisp, any resolution | any style: textures, outlines, soft shadows, dithering |
| Memory | little | atlases (MB) |
| Per update | changed polygon colour | changed sprite / palette / matrix |
| Best for | bars, floor plans, charts, text | diorama, devices, product turntable |
| Text | real crisp `Text` | baked into sprites unless overlaid as `Text` |

Recommendation: a **hybrid**. Text, walls, floors and chart bars as polygons or tiles (the 9.1 path); devices, furniture, decoration, glow and shadows as sprites. Both are display items composed by the same client loop. T1 (server pixels) stays for realistic or free-camera views; T3 (mesh once, camera per frame) is the principled form of the same trade, and the sprite scene is "T3 with the camera pre-baked into N angles". The server is better than the client at depth sorting (it passes a correct `zkey`), splitting occluding objects, picking, and choosing angle and level of detail.

## 9. Art direction proposal (a proposal, not a decision)

**General**: one deliberate style enforced by the asset pipeline: one projection (2:1 dimetric), one light direction (upper left), a 1-pixel darker outline, a fixed palette family of 64-128 colours (the rest of the 256 reserved for lights, states and text), a soft shadow ellipse under every object, a subtle Bayer dither only in gradients (sky, wall base). A server tool generates or validates all assets so new device sprites match.

| Use case | Style note |
|---|---|
| House | warm night palette: muted blue-grey walls, two wood floor tones, lamps as additive soft glows. A light turning on = (1) palette swap of that room's floor and wall indices to the "lit" variant (one table write) and (2) a glow sprite fading in over about 200 ms through 3-4 palette steps (not a full-screen blend). Doors as 2-3 frame sprites. Heat as a tinted translucent floor overlay. "Explode floors" = a slide of 20-40 px plus a darker shadow strip. |
| Dashboard / charts | flat "infographic" style: bars with a light top and a darker side, soft shadow, gradient background from a two-colour recipe; no texture needed |
| Maps | flat or low-poly map texture, fog gradient toward the horizon via per-scanline colour, billboard markers with outlines |
| Product viewer | neutral grey studio floor shadow, rim light baked into the frames, palette-swap colourways |
| Games | pixel isometric, or a flat-shaded "low-poly look" baked into sprites |

Day/night is one global palette; alarm states another: **state through palette, not through new art**.

## 10. Risks

| Risk | Why | Mitigation |
|---|---|---|
| **Z-order glitches in isometric sorting** | overlapping or tall objects have no perfect single order [S: Tiled forum above] | server computes `zkey` for the actual scene; split tall sprites; gate test for known bad pairs; one layer group per floor |
| **Memory fragmentation** | variable-size sprites in PSRAM | one arena for atlases, fixed object table, evict whole atlases |
| **Tearing on RGB LCDs** | drawing into the buffer being scanned | two or three frame buffers [S: ESP-IDF page] swapped on `on_vsync`; or compose in an SRAM band; accept partial tear only for tiny rects |
| **PSRAM bandwidth** | scan-out takes a large share; CPU and DMA each get half [S] | dirty rects, 8-bit atlases (half the reads), no full-screen blends; consider lower pixel clock or bounce-buffer mode (CPU price) [S] |
| **Flash access during scan-out** | shared SPI bus can corrupt the display [S] | keep atlases in PSRAM, do not read flash while drawing |
| **Cache thrashing from rotated sampling** | an affine sample walks the atlas diagonally | rotation only for small sprites; prefer pre-rendered angles and axis-aligned scaling [E] |
| **Crossfade between angles** | blends the full 768 KB frame each step | hard cut or wipe by default |
| **Asset size over Wi-Fi** | multi-MB atlases per angle | compress, cache per client, lazy angles |
| **8-bit frame buffer via bounce-buffer callback** | the callback runs per refresh; too slow means a shifted screen [S] | keep as an experiment (5.0); fall back to an RGB565 frame buffer |
| **Hostile server data** | oversized atlases, object floods, huge matrices | caps in STREAM_CAPS, reject in the parser, fuzz the record parsers (BAD ACTOR gate) |
| **Licensing** | GPL/LGPL/AGPL forbidden | below |

Licensing: LVGL (a candidate for the widget layer, not for this compositor) is **MIT** ([LVGL licence file](https://raw.githubusercontent.com/lvgl/lvgl/master/LICENCE.txt)). The compositor is first-party Rust, so it needs no new dependency. A deflate or image-decoding crate must have its licence checked (MIT/Apache/zlib only) before adoption; I did not verify any specific crate. The Game Engine Black Book LaTeX source is GPL [S: search summary of its repository], so read it for ideas only and copy no code or text.

## 11. Strong machines too: tiny memory, instant start (owner addition)

The same primitives (atlas, palette, sorted sprites, dirty rects) are cheap on a strong machine as well: a native OxiUI GPU window or a browser canvas draws a few hundred textured quads from one atlas, and a palette swap or tint is one uniform, not a re-render. The comparison below is about **overhead**, not peak speed.

| | Typical Electron + three.js dashboard | OxiUI native window or browser canvas with these primitives |
|---|---|---|
| Idle memory | 128 MB for a screen-recorder test app built with Electron [S: [Better Stack comparison](https://betterstack.com/community/guides/scaling-nodejs/tauri-vs-electron-vs-deno-vs-electrobun/); it does not say whether helper processes are summed, and gives no hello-world baseline]; 340 MB idle for a real logistics field-worker client, which a C++ rewrite brought to 12 MB [S: [Gerus Lab post](https://dev.to/gerus_team/electron-is-killing-your-app-we-rewrote-ours-and-got-27x-less-memory-usage-l21), a vendor with a rewrite motive]. Other quoted figures (an "empty" Electron app near 268 MB on macOS) came from search summaries I could not pin to a page, so they are not used | our native window measured **86 MB RSS in release** (owner figure); target **15-25 MB** [E, to be measured]. Browser canvas: the tab's own memory, plus atlases (a few MB at 8-bit) [E] |
| Startup | 273 ms median of 10 launches to first window for the test app (Better Stack); 4.2 s for the logistics client (Gerus Lab). The range shows startup depends mostly on the app, so compare the same page [S, same sources] | target well under 1 s for the native window; page costs only the first atlas download [E, to be measured] |
| Library size shipped | three.js core is about 500-600 KB minified and about 130-150 KB gzipped depending on version (for example r143: about 586 KB minified, about 148 KB gzipped); tree shaking helps only partly [S: [minime size tool](https://minime.stephan-brumme.com/threejs/143), [discourse thread](https://discourse.threejs.org/t/three-js-file-size-when-importing-via-npm-and-bundling-with-webpack/8904/2)], plus the Chromium runtime for Electron | no 3D engine: the compositor crate is a few tens of KB of compiled code [E, hypothesis]; the atlas is the asset |
| Per-update work | re-render the scene graph (GPU) | change a record (about 25 B) and redraw a dirty rect [E] |
| Needs a GPU | yes (WebGL) or slow software fallback | no: the same crate runs on the CPU; a GPU only accelerates it |

Caveats: the Electron numbers are two blog-grade data points (one from a vendor with a rewrite motive), not controlled benchmarks, and neither is a 3D dashboard; the sizes of three.js grow with versions. Our numbers are the owner's one measurement plus targets and must be measured on the same machine with the same dashboard (an A/B page: a 3D-looking dashboard in OxiUI native, OxiUI in a browser, and an Electron + three.js build; compare RSS summed over all processes, time to first frame, and CPU at idle). A frugal design also lowers the **floor**: the page works unchanged on the weak ESP32 board, an old PC or a terminal.

## 12. Ranked recommendation

Each step is a standalone slice.

1. **First slice: palette-based sprite compositor, shared crate, house plan example.** `no_std` Rust crate with an 8-bit atlas, a 256-entry palette, a z-sorted blit with dirty rectangles and double-buffered RGB565 output. Records from 7.2 without affine (SET_SPRITE, SET_POS, SET_VISIBLE, SET_PALETTE, SET_ANGLE, LABEL, HIT). Server side: atlases for 4 angles generated offline, text fallback from LABELs, `video/tiles` fallback from the same crate. This proves the whole pipe with the fewest features: no rotation, no blending.
2. **Glow and tint** (additive sprites, palette steps): the cheap, high-payoff "beautiful" part.
3. **Parallax and per-scanline gradient backgrounds** (recipes, not pixels).
4. **Axis-aligned scaled sprites**: prism bars, billboards, racing games.
5. **Affine 2x3 on small sprites** (logos, clock hands) after measuring; large affine (page-flip strips, Mode-7 ground) last and at reduced resolution.
6. **Hybrid with 9.1 polygons** for text, walls, bars.
7. Game layers (raycast columns, road segments) only when a real game appears.
8. A/B page against Electron + three.js (section 11) once the first slice runs in the native window and in the browser.

### What to measure on the real board after 2026-12-10

| # | Measurement | Why |
|---|---|---|
| 0 | **8-bit frame buffer expanded in a bounce-buffer callback (section 5.0):** does it hold 60 Hz at 800x480 without a shifted screen, and what CPU share does it use? | decides RGB565 vs 8-bit frame buffer for the first slice |
| 1 | PSRAM read and write MB/s with the LCD running at 800x480 (single, double buffer; bounce buffer on/off) | the design rests on it; forum numbers span 22-84 MB/s |
| 2 | Blit throughput (Mpx/s): 8-bit through palette to RGB565, from a PSRAM atlas and from an SRAM atlas, aligned and unaligned | sets the dirty-rect budget |
| 3 | The same with additive and half blend | glow cost |
| 4 | Axis-aligned nearest-neighbour scale Mpx/s | scaled sprites |
| 5 | 2x3 affine Mpx/s for 64x64, 200x200 and full screen | affine decision |
| 6 | Full-screen compose time and visible tearing with 1, 2 and 3 frame buffers | crossfade and page-flip decision |
| 7 | Atlas download plus decompress time over Wi-Fi (200 KB, 1 MB, 3 MB) | angle-switch strategy |
| 8 | Display glitches while Wi-Fi traffic and flash access run | the ESP-IDF warning |
| 9 | Free PSRAM after Wi-Fi, TLS and the app | atlas budget |
| 10 | Eye test: dither on/off, palette steps for the light fade (owner decides from screenshots) | art direction |

Expected fps [E, to be replaced by measurements]: dirty-rect scenes with few moving objects 30-60 fps; a handful of scaled sprites 30+ fps; affine on a few small sprites about 30 fps; full-screen effects roughly 10-25 fps.

## 13. Open questions

0. RGB565 or 8-bit indexed frame buffer (section 5.0)? Decide by measurement #0 first.
1. Does the panel use a 16-bit RGB565 bus, and what pixel clock does it need (sets the scan-out share)?
2. First angle set: 4 quarter turns or 2 (front, back)? Memory against usefulness.
3. Is a hard cut or wipe acceptable between angles?
4. Who produces the art: a server-side renderer of one 3D model (N angles, fits "server computes 3D to 2D") or hand-drawn pixel art (best look)?
5. Which atlas compression (deflate vs a custom palette RLE) fits permissive licences and the board's CPU?
6. Hybrid with 9.1: one shared display list, or two streams in one node?
7. Should the `scene2d` name be kept, given that its primitives (palette, tint, affine, camera angles) go beyond "console-style tile set"?

## 14. Sources

- ESP-IDF RGB LCD driver: https://docs.espressif.com/projects/esp-idf/en/stable/esp32s3/api-reference/peripherals/lcd/rgb_lcd.html
- ESP32-S3 PSRAM throughput threads: https://esp32.com/viewtopic.php?p=95520 and https://esp32.com/viewtopic.php?p=112413
- LVGL ESP32-S3 benchmark notes: https://github.com/Lzw655/esp-bsp/blob/master/components/esp_lvgl_port/docs/performance.md
- Wikipedia: [Isometric video game graphics](https://en.wikipedia.org/wiki/Isometric_video_game_graphics), [Filmation](https://en.wikipedia.org/wiki/Filmation_(game_engine)), [Mode 7](https://en.wikipedia.org/wiki/Mode_7), [Sega Super Scaler](https://en.wikipedia.org/wiki/Sega_Super_Scaler), [2.5D](https://en.wikipedia.org/wiki/2.5D), [Space Harrier](https://en.wikipedia.org/wiki/Space_Harrier), [Wolfenstein 3D](https://en.wikipedia.org/wiki/Wolfenstein_3D), [Myst](https://en.wikipedia.org/wiki/Myst), [Elite](https://en.wikipedia.org/wiki/Elite_(video_game)), [Star Fox](https://en.wikipedia.org/wiki/Star_Fox_(1993_video_game)), [.kkrieger](https://en.wikipedia.org/wiki/.kkrieger), [Palette](https://en.wikipedia.org/wiki/Palette_(computing)), [Ordered dithering](https://en.wikipedia.org/wiki/Ordered_dithering)
- SNES: [Mode 7 transform](https://snes.nesdev.org/wiki/Mode_7_transform), [Color math](https://snes.nesdev.org/wiki/Color_math), [HDMA gradient example](https://k0b3n4irb.github.io/opensnes/examples_graphics_effects_gradient_colors.html)
- Colour cycling: [GDC talk by Mark Ferrari](https://gdcvault.com/play/1023586/8-Bit-8-Bitish-Graphics), [Canvas Cycle](https://experiments.withgoogle.com/canvas-cycle), [summary](https://www.wikiwand.com/en/articles/Color-cycling)
- Fallout sprite directions: [FRM format](https://falloutmods.fandom.com/wiki/FRM_File_Format), [8-direction thread](https://nma-fallout.com/threads/fot-frms-8-directional.190966)
- Isometric depth sorting (community): https://discourse.mapeditor.org/t/isometric-depth-sorting/736
- PS1 affine mapping: https://www.libretro.com/index.php/mednafenbeetle-psx-pgxp-arrives/?amp=1
- Game Engine Black Book (reading only): https://fabiensanglard.net/gebbwolf3d
- Electron and three.js overhead: [Electron performance guide](https://electronjs.org/docs/latest/tutorial/performance), [Better Stack comparison](https://betterstack.com/community/guides/scaling-nodejs/tauri-vs-electron-vs-deno-vs-electrobun/), [Gerus Lab post](https://dev.to/gerus_team/electron-is-killing-your-app-we-rewrote-ours-and-got-27x-less-memory-usage-l21), [three.js size tool](https://minime.stephan-brumme.com/threejs/143), [three.js forum](https://discourse.threejs.org/t/three-js-file-size-when-importing-via-npm-and-bundling-with-webpack/8904/2)
- LVGL licence: https://raw.githubusercontent.com/lvgl/lvgl/master/LICENCE.txt
