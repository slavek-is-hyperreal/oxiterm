# Entering the embedded world through the smart-home hobbyist community

Research note, 2026-11-30. Question from the owner: what to give the smart-home community, which compatibilities are needed, which example projects and demos. Everything marked "(guess)" is an estimate, not a measurement. Dates and star counts were read on 2026-11-30 from GitHub's API or from the pages named; they go stale quickly.

Evidence limits: no Reddit thread was found (the one query that included "reddit" returned only the Home Assistant forum, GitHub, blogs and docs; a Reddit-restricted search is blocked for the tool, so Reddit was not searched directly). Pain-point evidence below therefore comes from the HA community forum, not r/homeassistant, r/esp32 or r/homeautomation; check those by hand before quoting "the community says". Matter/Thread, Node-RED, openHAB and ioBroker were only checked for licences and star counts, not studied.

## 0. Short version

1. **The idea in `docs/iot-screens.md` ("zero layout on the device, no reflash") is no longer unique.** In September 2026 the project now called Tessera (earlier "ESP Screens") shipped exactly that pitch for Home Assistant: drag-and-drop editor, no YAML, no reflash, 800x480-class Waveshare 4.3" supported. It has 1419 GitHub stars about 2.5 months after the repository went public. `iot-screens.md` section 1 still names openHASP as the closest competitor; that table is stale (see section 5).
2. **A second, closer architecture already exists:** Remote WebView renders the HA dashboard in headless Chromium on a server and streams JPEG tiles to an ESP32-S3 panel (Sep 2025). So "server renders, thin screen paints" is proven demand, with a pixel-tile approach.
3. **What is still open and ours:** one page source that also works over SSH, in a browser and on a phone; shared state across all screens; a typed sandboxed scripting language on the device side; a permissive licence (Tessera is AGPL-3.0 now; ESPHome's C++ is GPLv3).
4. **Cheapest first deliverable that works before the board arrives (2026-12-10):** the Home Assistant bridge (roadmap `U.Screens-2` / `U.Apps`) as a plain Docker image, with the demo "one HA entity updates a phone, a Pi kiosk and an `ssh` session at once". The ESP32 thin client follows when the hardware is here.
5. **Cameras on a panel are the strongest demo and the least ready.** The wire has no media path for thin clients today (video is a DOM overlay in the browser only, ARCHITECTURE.md section 7c), and the roadmap has no stage called `U.Stream`. It has to be added as a new stage.

## 1. The ecosystem and its people

| Piece | What it is, what the community does with it | Licence | Size / activity (2026-11-30) |
|---|---|---|---|
| [Home Assistant core](https://github.com/home-assistant/core) | The hub. Entity/state model, automations, dashboards (Lovelace, now "Sections"), thousands of integrations. | Apache-2.0 | 92.5k stars, pushed today |
| [HA frontend](https://github.com/home-assistant/frontend) | Dashboard UI, custom cards come from the community. | Apache-2.0 | 5.8k stars |
| [HACS](https://github.com/hacs/integration) | Community store for custom integrations and cards; the normal way hobbyists distribute extras. | MIT | 7.9k stars |
| HA apps (formerly "add-ons") | Docker containers managed by the Supervisor, with optional ingress (HA does the login). Only on HA OS / Supervised installs. [Docs](https://developers.home-assistant.io/docs/apps/presentation) | n/a | n/a |
| [ESPHome](https://github.com/esphome/esphome) | YAML-defined ESP32/ESP8266 firmware, native API to HA, OTA, `display`, `touchscreen` and [LVGL](https://esphome.io/components/lvgl/) components (LVGL 9; ESP32/RP2040; PSRAM recommended), [external components](https://esphome.io/components/external_components/) from git. De facto standard for HA-linked DIY devices. | Mixed: C++ runtime GPLv3, Python and the rest MIT ([LICENSE](https://raw.githubusercontent.com/esphome/esphome/dev/LICENSE)) | 12.2k stars, pushed today |
| [ESP Web Tools](https://github.com/esphome/esp-web-tools) | Browser flasher (WebSerial, manifest JSON, optional Improv Wi-Fi). Needs HTTPS, Chrome/Edge/Firefox-class browsers, not iOS ([docs](https://esphome.github.io/esp-web-tools/)). | Apache-2.0 | 707 stars |
| [Tasmota](https://github.com/arendst/Tasmota) | Alternative firmware for off-the-shelf devices, MQTT-first. | GPL-3.0 | 25k stars |
| [Zigbee2MQTT](https://github.com/Koenkk/zigbee2mqtt) | Zigbee devices to MQTT. | GPL-3.0 | 15.9k stars |
| MQTT + [HA discovery](https://www.home-assistant.io/integrations/mqtt/#mqtt-discovery) | Topic `homeassistant/<component>/<id>/config` with a JSON payload creates entities (light, sensor, button, camera, image, update, ... and a `device` block). Needs a broker (Mosquitto). | docs | n/a |
| [Node-RED](https://github.com/node-red/node-red) | Flow-based automation; function nodes run JavaScript. | Apache-2.0 | 23.9k stars |
| [openHAB](https://github.com/openhab/openhab-core), [ioBroker](https://github.com/ioBroker/ioBroker) | Other hubs; smaller communities. | EPL-2.0 / MIT | 1.2k / 1.4k stars |
| [LVGL](https://github.com/lvgl/lvgl) | The embedded GUI library behind ESPHome LVGL and openHASP. | MIT | 25.3k stars |
| [openHASP](https://github.com/HASwitchPlate/openHASP) | ESP32 + LVGL panel firmware driven over MQTT with JSON page files; its own HA component. | MIT | 1037 stars, last push 2026-11-26 |
| [go2rtc](https://github.com/AlexxIT/go2rtc) | Camera stream re-packager (RTSP/WebRTC/MJPEG); built into HA since 2024.11 on Docker-based installs ([HA docs](https://www.home-assistant.io/integrations/go2rtc)). | MIT | 14.8k stars |
| [Frigate](https://github.com/blakeblackshear/frigate) | Local NVR with object detection; HA integration. | MIT | 38k stars |

**Community habits worth knowing.**
- The HA forum category "Share your Projects" is where panel and ESPHome-display projects are posted and discussed (examples: the [Guition 4" LVGL thread](https://community.home-assistant.io/t/guition-4-480x480-esp32-s3-4848s040-smart-display-with-lvgl/729271), 50+ pages; [Sunton 4.3" CYD config](https://community.home-assistant.io/t/esp32-8048s043-sunton-4-3-cyd-config/780603); [Waveshare ESP32-S3 4.3" threads](https://community.home-assistant.io/t/esp32-s3-4-3inch-capacitive-touch-display-from-waveshare/658279)).
- "Month of What the Heck?!" (WTH) is an HA event for annoyances and suggestions ([2024 post](https://home-assistant.io/blog/2024/11/30/the-month-of-what-the-heck)). It ran in 2020, 2022, 2024 and 2026, and the 2026 edition ends today (2026-11-30), so it is not a launch vehicle; the next one is probably two years away. The forum Feature Requests category is archived in favour of GitHub.
- The hardware people buy: CYD (ESP32-2432S028, 2.8", 320x240, resistive, about 15 EUR), Guition ESP32-S3-4848S040 (4", 480x480), Waveshare ESP32-S3-Touch-LCD-4.3 (800x480), Sunton 8048S043 (4.3", 800x480), bigger P4 panels. Our board (4.3" 800x480 N16R8) is squarely in this group.
- Hardware fragmentation is the main practical complaint: "similarly named panels can differ internally" (display controller, touch chip), per the [Tessera review](https://www.simon42.com/tessera-esp32-touch-display-home-assistant/) and several replies in the [Tessera announcement](https://community.home-assistant.io/t/introducing-esp-screens-beautiful-cheap-esp32-touch-screens-for-every-room-managed-from-home-assistant/1025191) (wrong board bought, scrambled CYD display, unsupported Hosyond clone).

## 2. Pain points (with evidence) and what OxiUI / OxiScript could say about them

All evidence is from the HA forum or project pages; none from Reddit (see limits above).

| Pain point | Evidence | Our angle | Strength of the claim |
|---|---|---|---|
| LVGL in ESPHome YAML is verbose, errors surface only as C++ compile errors, no entity-to-widget binding, every layout change means recompile + OTA | [ESPHome LVGL vs openHASP](https://community.home-assistant.io/t/esphome-lvgl-vs-openhasp/825741) (Jan-Jun 2025, "main frustration" = hand-written two-way state sync) | THTML `bind-state` and `event-htmx` already bind state to widgets; layout lives on the server, no reflash | Works today for terminal/web; on the ESP32 it is a hypothesis until U.Screens-3 exists |
| Adapting shared modular configs to a new board breaks builds | [agillis modular buttons](https://github.com/agillis/esphome-modular-lvgl-buttons), Guition thread (build errors, font paths) | The thin client has no per-screen build at all; one firmware per board model | Hypothesis; fragmentation just moves into our firmware (section 6) |
| People avoid hand-writing YAML | Tessera (1419 stars in about 2.5 months), [GUI YAML generator for CYD](https://community.home-assistant.io/t/gui-yaml-generator-for-cyd-cheap-yellow-display-esphome-home-assistant-dashboards/1015629) | Same market need; Tessera already serves it | Demand is proven. It is not a differentiator for us |
| Wall tablets are heavy; HA dashboards on weak screens | `iot-screens.md` section 1; [WallPanel add-on thread](https://community.home-assistant.io/t/wallpanel-addon-wall-panel-mode-for-your-home-assistant-dashboards/449857) (many pages of screensaver/layout fixes) | Kiosk browser on a Pi works today with our web client | Works today |
| Full browser UI wanted on cheap panels | [Remote WebView](https://community.home-assistant.io/t/remote-webview-shows-ha-web-dashboard-on-esp32-s3-based-screen/929258) and [RemoteWebViewServer](https://github.com/strange-v/RemoteWebViewServer) (MIT, 171 stars): headless Chromium, JPEG tiles over WebSocket, 58 ms full frame self-test, beta | Cell-diff / display-list stream instead of pixels: crisp text, less bandwidth, SSH too | **Hypothesis**: measure bytes per interaction and latency against their numbers before claiming anything |
| Server-rendered image on a dumb panel | [Marquee "screenshot sidecar"](https://community.home-assistant.io/t/show-your-plex-emby-jellyfin-now-playing-card-on-a-cheap-esp32-touch-panel-esphome-a-tiny-screenshot-sidecar/1021422) (Aug 2026): headless Chromium to JPEG, panel shows it; the author calls the panel "dumb" by design | Confirms people accept the thin-screen model when it saves them effort | Evidence of acceptance |
| Camera images on cheap panels | Tessera: "the CYD has no image storage, so covers and camera images aren't supported there"; [RTSP server docs](https://esphome.io/components/rtsp_server/): 5 fps from an ESP32 *acting as camera* (not a display figure) | Server decodes and re-encodes to what the panel can show (section 4, demo D) | Not buildable yet (no media path on the thin client wire) |
| Scripting on devices | Template/Jinja in HA and function nodes in Node-RED run unsandboxed in the hub; ESPHome lambdas are raw C++ | OxiScript: typed, sandboxed Wasm, capabilities through `main` | Language exists; on-device path (`micro`, w2c2, 8.S3) not built |
| Flashing and OTA | ESPHome OTA praised as reliable in the openHASP thread; openHASP users hit missing OTA between versions | ESP Web Tools + a manifest for first flash; OTA must be a launch requirement, not later | Needs work (section 3) |

Not evidenced and not claimed: that people dislike HA's own dashboards on phones (they mostly like them). The target is the wall panel and the cheap screen, not the phone.

## 3. What to give them: options ranked by effort versus payoff

Effort figures are guesses in agent-days of the usual project workflow; none is measured.

| # | Deliverable | What it needs | Payoff | Effort (guess) | Roadmap |
|---|---|---|---|---|---|
| 1 | **HA bridge as a Docker image**, then wrapped as an HA app with ingress | HA WebSocket API: `auth` with a long-lived token (or, when run as an HA app with `homeassistant_api: true`, `SUPERVISOR_TOKEN` against `ws://supervisor/core/websocket`, so no user token is needed; [docs](https://contributors.home-assistant.io/apps/guides/communication/). Caveat from the docs: through that proxy the app acts as an HA administrator), `subscribe_entities` (compact, what the frontend uses; avoids admin-only `subscribe_events`), `get_states`, `call_service` ([API doc](https://contributors.home-assistant.io/core/internals/websocket-api/)). Maps entities to state patches (`POST /sessions/{id}/patch`) and `event-htmx` actions to service calls. | Immediately usable by anyone who already runs a browser kiosk on a Pi or old tablet; no hardware needed. Docker first because apps only exist on HA OS/Supervised; Tessera also ships a separate Docker guide. | 4-7 days (guess) | `U.Screens-2` / `U.Apps` (exist, status idea) |
| 2 | **Device identity, routing table, group patches** | Per-device token to page/size/group; `POST /groups/{name}/patch` | Without it, "same state on every screen" cannot be shown. | 5-8 days (guess) | `U.Screens-1` (exists) |
| 3 | **ESP32-S3 thin client + web flasher** | Rust firmware decoding the cell-diff stream, bitmap font, GT911 touch; [ESP Web Tools](https://github.com/esphome/esp-web-tools) manifest and Improv Wi-Fi for first setup; OTA | The "flash it from a web page" moment the community expects. | 10-20 days (guess), after hardware | `U.Screens-3`, `8.S3`, `8.S3w` |
| 4 | **MQTT screen entities** (new): screen backlight, current page, "show alert" published through HA MQTT discovery | Broker dependency; `homeassistant/<component>/<id>/config` payloads (light, select, button, event) | Lets HA automations control a screen without a custom integration. Many users already run Mosquitto. | 3-5 days (guess) | **New stage `U.Screens-5`** |
| 5 | **Frame pipe for media on thin clients** (new): server decodes a camera/MJPEG/RTSP source via go2rtc and sends JPEG for a rectangle | New wire message for thin clients; client JPEG decode (software on S3, hardware on P4) | Camera and album-art tiles, the demos people ask for. | 8-15 days (guess) | **New stage `U.Stream`** (see below), prerequisite for `U.Screens-4`/`9.2` tier 1 |
| 6 | **OxiScript automations as a sandboxed alternative to HA templates / Node-RED functions** | Needs HA host interface (`host:ha` style capability), 8.S1 script element, host/web/server targets | Strong for the language story, but a hobbyist adopts it only after the screens work. | 10+ days (guess) | Future OxiScript stage, after `8.S3` |
| 7 | ESPHome external component | A component that makes an ESPHome firmware talk to our server | Would reach existing ESPHome users, **but** see licensing below. | 5-10 days (guess) | Not recommended first |
| 8 | HA custom integration via HACS | A Python integration creating entities for screens | Nice entity model, but duplicates item 4 for more work and needs HA-version maintenance. | 8+ days (guess) | Defer; revisit if item 4 is not enough |

**`U.Stream` does not exist in the roadmap.** A grep of `docs/` for `U.Stream` finds nothing, and `docs/roadmap/oxiui.md` has no frame-pipe stage. What does exist: `<video>` is a browser DOM overlay fed by wire bytes `0x20`/`0x21` and the media rows say "overlay (rejected for now to avoid a wire bump)" (`ARCHITECTURE.md` section 7c, `oxiui.md` U.Apps "media as display-list items vs overlay"). `iot-screens.md` section 4.1 describes a `<scene>`/media pipe that also carries camera feeds but no stage owns it, except `9.2` for tier 1 3D. The thin client has no DOM, so camera support needs a new wire item. Proposal: add `U.Stream` (server decode/encode of a media rectangle for non-browser clients), and make the owner decide the wire bump that was rejected earlier.

### Required compatibilities

- **HA WebSocket API** (token auth, `subscribe_entities`, `call_service`), entity registry for names/areas so pages can be generated. Documented and stable.
- **MQTT + discovery** for screen-as-entity (item 4). Retained config messages; an empty payload removes an entity.
- **First flash:** ESP Web Tools manifest (needs HTTPS hosting and CORS headers if the firmware is on another host), Improv Wi-Fi over serial. Our own `oxi flash` (8.S3) covers the developer flow; the web flasher (8.S3w) is the hobbyist flow.
- **OTA** must work from day one (the openHASP thread shows what an update path that breaks costs).
- **Cameras:** go2rtc is built into HA on Docker-based installs; HA's own stream pipeline plays only H.264/HEVC ([ESPHome RTSP docs](https://esphome.io/components/rtsp_server/)), and the S3 has no hardware H.264 decoder, so the realistic chain is camera/Frigate -> go2rtc -> our server -> JPEG for the rectangle -> software JPEG decode on the S3. P4 boards have a hardware JPEG decoder (Remote WebView client uses it).
- **Doorbell/NVR practice:** users of Reolink PoE doorbells run Frigate Card with go2rtc in WebRTC mode on the camera's sub-stream and need HTTPS for it ([forum thread](https://community.home-assistant.io/t/homeassistant-and-reolink-doorbell-poe/485857?page=11)); a server-side go2rtc/Frigate source is therefore the normal input for `U.Stream`. Amcrest and Fully Kiosk were not researched.
- **Local-only, no cloud account.** This community expects it (see section 6).
- **Boards to target after the first one:** Guition 4848S040 (480x480), Waveshare 4.3", Sunton 8048S043, CYD (see CYD note in section 4).

### Licensing (our rule: permissive dependencies only)

| Component | Licence | Use |
|---|---|---|
| HA core, HA frontend, ESP Web Tools, Node-RED | Apache-2.0 | May depend on or copy with notice |
| LVGL, openHASP, go2rtc, Frigate, HACS, aioesphomeapi (client library for the ESPHome API), RemoteWebView server and client | MIT | May depend on or copy with notice |
| ESPHome Python and other non-C++ files | MIT | OK |
| ESPHome C++ runtime (`.c .cpp .h .hpp .tcc .ino`) | **GPLv3** | Reference only. A firmware that links ESPHome's C++ becomes a GPLv3 combination. This is why a standalone Rust thin client (`U.Screens-3`) keeps our licence clean while an "ESPHome external component" (item 7) would not. |
| Tasmota, Zigbee2MQTT | GPL-3.0 | Reference only |
| Tessera / `homeassistant_espscreen` | **AGPL-3.0** now (releases up to 0.4.38 were MIT, per [simon42](https://www.simon42.com/tessera-esp32-touch-display-home-assistant/); latest tag `screens-v0.4.110`) | Reference only for current code; do not copy |
| openHAB core | EPL-2.0 (weak copyleft, not on our permissive list) | Reference only, owner decision if ever needed |
| Open Home Foundation "Works with Home Assistant" / "Made for ESPHome" | Certification programmes, not code licences; libraries behind a certified integration must be OSI-licensed ([compliance guide](https://works-with.home-assistant.io/resources/wwha-compliance-guide/)) | Not relevant to a screen layer for now |

The owner's standing rule is to inform trade-offs, not forbid them, so the ESPHome-component path is a decision, not a ban: it gives reach into the largest firmware base at the price of GPLv3 on that firmware binary.

## 4. Demos and example projects

What makes a demo spread in this community (from the threads above, not from a measurement of virality): a photo or short video of a real panel on a wall; a cheap, named board people can buy today (the best threads list exact AliExpress models); a one-step install (Tessera: "no YAML, no reflashing"; Remote WebView: install unclear was the top complaint); a config someone can copy and a clearly stated limit (Tessera's review lists what does not work).

| Demo | What it shows | Works when | Notes |
|---|---|---|---|
| **A. One toggle, three screens** | An HA light toggled on one screen changes a phone browser, a Pi/tablet kiosk and an `ssh` terminal at the same moment | After item 1 and group patches (item 2); uses today's web client | Nobody else can show the SSH part. Needs no ESP32. |
| **B. Thermostat / room controller on the 800x480 board** | Touch, shared state with demo A's screens, offline indicator | After `U.Screens-1` and `-3` | The classic first panel: climate, lights, one sensor graph. |
| **C. Energy dashboard** | Live power flow from HA energy entities, graph over history | After item 1 | Plays to a core HA audience; Tessera has a live energy card, so it is table stakes. |
| **D. Doorbell on the panel** | On a doorbell event, the panel shows the camera for 20 s with touch to open/close | After `U.Stream` (item 5) and U.Screens-3 | Most viral, least ready. Honest limit: S3 software JPEG decode; the camera must be re-encoded by the server to fit. The ESPHome-as-camera 5 fps figure does not apply here. |
| **E. 3D floor plan** | Rooms as vectors with lights lit, tap a room | After `9.1` (tier 2) | A "wow" demo that Tessera/openHASP cannot match; it depends on a Phase 9 stage that is "draft, not scheduled" (O-10). |
| **F. Terminal-mode SSH dashboard** | `ssh home.local` shows the same house | Works for the base case today (OxiTerm core) | Fits the hobbyist taste for terminals; cheap to film. |

**The Cheap Yellow Display.** The CYD is a classic ESP32 (no S3), 320x240, resistive touch, no PSRAM guaranteed. The original `iot-screens.md` sizing (40x15 cell grid) is plausible for a cell-diff client, so "works on the CYD" can be a goal for demos A/B. A camera feed on the CYD is not plausible (Tessera skips it there too). Say "CYD supported for controls, camera needs an S3/P4 board" up front. The 320x240 grid has to be measured; this is an estimate.

**Where to post** (all after something works; nothing was posted or contacted for this note): the HA community forum "Share your Projects"; r/homeassistant and r/esp32; the ESPHome Discord; YouTube creators who review panels (channel names were not researched). Lead with a 30-60 second video of demo A on real hardware plus a link that installs in one step.

## 5. Competition and what we say about it

| Project | Model | Layout lives | Licence | Maturity | Where we differ (with honest status) |
|---|---|---|---|---|---|
| ESPHome LVGL | UI compiled into firmware, YAML | device | GPLv3 (C++) | Standard, big community | Layout change = recompile + OTA. We: layout on server (hypothesis on ESP32, works for web/SSH) |
| openHASP | LVGL + MQTT, JSON page files | device (uploaded) | MIT | 1037 stars, active | Absolute X/Y layout, config in several places, no web/SSH |
| **Tessera** (ex-ESP Screens) | HA app builds ESPHome firmware; editor sends layouts | tile layouts from an HA app, rendering on device (ESPHome LVGL) | AGPL-3.0 | 1419 stars, release `screens-v0.4.110` on 2026-11-29, about 30 open issues per simon42 | Owns "no YAML, no reflash, 800x480 supported". We cannot win on setup simplicity alone. Our differences: one source for SSH/web/phone/panel; arbitrary THTML pages beyond tiles; OxiScript; permissive licence. HA-only is its limit and our extension. |
| **Remote WebView** | Chromium renders the HA dashboard; JPEG tiles over WebSocket | server | MIT | 171 stars, beta | Full browser fidelity for free. We: lower bytes and sharper text *if* the cell/display-list wire measures better (not measured); non-browser sources. |
| HA dashboards on tablets / Fully Kiosk / WallPanel | browser per screen | server | various | Mature | Heavy; weak tablets struggle. Ours is lighter per screen in principle (not measured). |

Maintenance follow-up (not done here, one new file only): the comparison table in `docs/iot-screens.md` section 1 and its claim of openHASP being "the closest competitor" should be updated with Tessera and Remote WebView, and the ESP32 sizing example in section 2 is already marked as predating the board.

## 6. Risks

- **A fast-moving competitor on the same pitch** (Tessera: about 20 releases between 2026-10-23 and 2026-11-29). Do not position as "HA panels without YAML". Position as "the same UI on a panel, in a browser, over SSH, scriptable and permissively licensed".
- **Expectations:** local-only, no cloud, no account, works with HA OS and with Docker, OTA from day one, a clear list of supported boards (see the reply thread to the Tessera announcement for how fast "wrong board" support questions arrive).
- **Support burden:** hardware fragmentation (display controller and touch chip differences between clones). Mitigation: support one board model at launch (the owner's), publish the exact AliExpress/Waveshare model, list others as "experimental" as Tessera does.
- **Single point of failure:** panels are blank without the server. Keep-last-frame and a visible disconnected indicator are launch requirements (`iot-screens.md` section 6).
- **Security:** per-device tokens, LAN-only default binding, no cross-device session access; an HA token with admin rights is a bigger risk than a read-only one; prefer `subscribe_entities` with a limited user.
- **Promise ahead of the board:** the ESP32 thin client, the S3 camera path and tier-2 3D are all unmeasured. Make no performance claim in a public post before OxiPerf-style numbers exist (also consistent with `D-20`: no claim on the sites without measurements).
- **Messaging gap:** our project is "built by AI agents under supervision". Judgement, not evidence: expect scepticism about AI-built code (Remote WebView's author felt the need to flag that its first client has "a lot of AI-generated code"). Say it plainly and let measured results speak.

## 7. Recommended entry plan (three steps)

All effort numbers are guesses.

| Step | What | Done when | Effort (guess) | Roadmap mapping |
|---|---|---|---|---|
| **1. First deliverable** | HA bridge as a Docker image (WebSocket API client, `subscribe_entities`, entity-to-state patches, `event-htmx` to `call_service`), plus `U.Screens-1` group patches. HA-app wrapper with ingress after Docker works. | Two devices in one group follow one HA light, on a real HA install (U.Screens-1 gate) | 8-14 days (guess) | `U.Screens-2` + `U.Apps` + `U.Screens-1`; new sub-stage id `U.Screens-2a` (Docker) and `U.Screens-2b` (HA app) proposed |
| **2. First demo** | Demo A: toggle on a Pi kiosk, a phone and an `ssh` session at once, filmed. When the 4.3" board arrives (after 2026-12-10), add it: first flash with `oxi flash` (8.S3), then ESP Web Tools (8.S3w). | A 45-second video; one-command start for the bridge; the ESP32 added only once `U.Screens-3` works | 3-5 days for A (guess); +10-20 days when adding the S3 client (guess) | `U.Screens-1`, then `U.Screens-3`, `8.S3`, `8.S3w` |
| **3. First community post** | Post in HA "Share your Projects": video, one-step install, list of what does not work yet, measured numbers for latency and bytes per interaction next to Remote WebView's published numbers, the licence stated. Cross-post to r/homeassistant after the forum post has had replies. | One post, honest limits section, no unmeasured claims | 1-2 days (guess) | none (communication); depends on step 2 |

Then, in order: `U.Stream` (new) for the doorbell demo; `U.Screens-5` (new, MQTT screen entities); OxiScript automation stage after `8.S3`; Phase 9 tier 2 for the floor plan demo. New stage ids proposed in this note: `U.Screens-2a`, `U.Screens-2b`, `U.Screens-5`, `U.Stream`. Owner decides whether they enter the roadmap.

### Open questions for the owner

1. Is the ESPHome external component path (GPLv3 firmware) wanted at all, or is the standalone Rust thin client the only firmware?
2. Wire bump for media on thin clients (earlier "rejected for now"): accept for `U.Stream`?
3. Post as "the OxiTerm project" or personally? (Dev-blog rule: only the owner and lead Claude post.)

## Sources

- [Home Assistant core](https://github.com/home-assistant/core), [frontend](https://github.com/home-assistant/frontend), [HACS](https://github.com/hacs/integration) (GitHub API, 2026-11-30)
- [HA WebSocket API](https://contributors.home-assistant.io/core/internals/websocket-api/), [HA MQTT discovery](https://www.home-assistant.io/integrations/mqtt/#mqtt-discovery), [HA go2rtc](https://www.home-assistant.io/integrations/go2rtc), [HA apps docs](https://developers.home-assistant.io/docs/apps/presentation)
- [ESPHome repo](https://github.com/esphome/esphome), [LICENSE](https://raw.githubusercontent.com/esphome/esphome/dev/LICENSE), [LVGL docs](https://esphome.io/components/lvgl/), [external components](https://esphome.io/components/external_components/), [RTSP server](https://esphome.io/components/rtsp_server/), [ESP Web Tools](https://esphome.github.io/esp-web-tools/)
- [Tessera announcement (forum, Sep 2026)](https://community.home-assistant.io/t/introducing-esp-screens-beautiful-cheap-esp32-touch-screens-for-every-room-managed-from-home-assistant/1025191), [simon42 review (Oct 2026)](https://www.simon42.com/tessera-esp32-touch-display-home-assistant/), [repo](https://github.com/MaxGramser/homeassistant_espscreen)
- [Remote WebView thread (Sep 2025)](https://community.home-assistant.io/t/remote-webview-shows-ha-web-dashboard-on-esp32-s3-based-screen/929258), [server repo](https://github.com/strange-v/RemoteWebViewServer), [client repo](https://github.com/strange-v/RemoteWebViewClient)
- [ESPHome LVGL vs openHASP (2025)](https://community.home-assistant.io/t/esphome-lvgl-vs-openhasp/825741), [openHASP](https://github.com/HASwitchPlate/openHASP), [Marquee sidecar (Aug 2026)](https://community.home-assistant.io/t/show-your-plex-emby-jellyfin-now-playing-card-on-a-cheap-esp32-touch-panel-esphome-a-tiny-screenshot-sidecar/1021422)
- [Month of WTH 2024](https://home-assistant.io/blog/2024/11/30/the-month-of-what-the-heck), [Works with Home Assistant compliance guide](https://works-with.home-assistant.io/resources/wwha-compliance-guide/)
- Repo docs read: `README.md`, `docs/ARCHITECTURE.md`, `docs/iot-screens.md`, `docs/roadmap/oxiui.md`, `docs/roadmap/oxiscript.md`, `AGENTS.md`
