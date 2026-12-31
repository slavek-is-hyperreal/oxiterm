# OxiUI roadmap for visitors

<!-- This file is the plain-English version of `docs/roadmap/oxiui.md` (the developer roadmap). The website's Roadmap page is built from both: the **status** of every stage comes from the developer roadmap, the **names, descriptions and groups** come from this file. When a stage is added to the developer roadmap, it needs a row here too, and in `public/pl/` (the Polish version); the site build fails otherwise. -->

OxiUI lets you describe a screen once, in a small HTML-like markup (THTML) and a CSS-like style language (TCSS), and show the same page in many places: in a terminal over SSH, in a web browser, on a Linux screen without a desktop, and, planned, in a native window and on Android. A server can draw the page and stream it to a thin client, or the same code can run inside the browser itself.

## What works today

- Pages in a terminal over SSH, with mouse, keyboard, images and windows you can drag.
- The same pages in a browser, either as text cells or as smooth graphics with proportional text. The graphics mode (a canvas client) draws a frame that looks like a desktop window, with a title and minimise, maximise and close buttons; it is still a web page. Pages can also contain draggable windows of their own (OxiDESK).
- A mode where the whole engine runs inside the browser, with no server needed after the page loads.
- Hover effects, and phones: one-finger scrolling, the on-screen keyboard (long pastes and dictation arrive whole), pages that fit a phone screen.
- A software renderer for the Linux screen without a desktop, and a graphics-card renderer that is tested without a window.
- A way for an application server to react to clicks and push changes to a page.
- Accessibility for web pages, through a hidden structure that screen readers can read.
- A native desktop window (thin client, merged 2026-12-01): it connects to an OxiUI server, draws with the graphics card, takes mouse and keyboard input and handles sharp (high-density) screens. It is new and has seen little real-world use.
- Boxes that scroll on their own, and chat-like views that stay at the bottom while new text arrives.
- Old terminals: the same page on terminals from the 1970s to today (fewer colours, plain-ASCII frames, a numbered menu on a teletype). Telnet and serial lines are not done.
- Real Rive animations in the browser and in local mode, played by the official Rive player (see the gallery).
- Small OxiScript scripts inside pages (`<script lang="oxs">`), with the same behaviour on the server and in the browser, and a chat demo where you bring your own Gemini key (the key stays in your browser).
- A `<canvas>` element that a page script draws on (`host:canvas`, one per page). Terminals and browser cell mode show it as half blocks; pixel-exact drawing in the browser waits for the stream protocol (planned).

## What comes next

- The native window running the page engine itself (today it needs a server), free-form shapes and image textures in it, native accessibility, and an Android app.
- Smoother animation computed in the browser, with strict rules for sensitive pages.
- More for scripts in pages: talking to the page's application server, and mixed pages drawn partly by the server and partly in the browser.
- A runner for the Linux screen without a desktop, and later a full small desktop on top of it.
- Measured numbers for memory use and speed, and a public demo server.
- Ideas that are not scheduled: 3D, networked screens, extra accessibility paths.

## How far to trust this

These are young projects and nothing here is guaranteed before version 1.0. The work is done by AI agents under the supervision of one owner. After every finished stage, a separate adversarial agent (the "BAD ACTOR") tries to break it, and what it finds is fixed before the stage is accepted. Stages marked "idea" are only thoughts so far.

## Groups

### Foundations that already work
How pages are drawn, laid out and sent to clients.
Stages: 0, 1, 2, 3a, 3b, 3c, 4, 5.0, 5.1, 6

### Terminal and apps
Terminals over SSH, windows, and application servers.
Stages: Terminal baseline, OxiDESK window features, App Server, U.Archaic, U.Term, U.Idle, U.Quirks, U.Apps, U.Secure

### Browser and local mode
Running the page engine in the browser, and making the browser painter better.
Stages: 7.1, 7.6, Showcase, Sites deploy, U.WebGPU, U.Hover, U.Media, U.Stream, U.Mode, U.Polyglot, U.Text, U.Mix, U.Rive, U.S1, U.Scroll, U.Table, U.Chart, U.PatchOps, U.Panel, U.ChatDemo

### Graphics card and native window
Drawing with the graphics card and opening a native desktop window.
Stages: 5.2, 5.3, 5.4, 5.5, 5.6, 5.7, U.KernelDraw, U.Cpu, U.Damage

### Screens, devices and Linux without a desktop
Running on a bare Linux screen, on Android and on small networked screens.
Stages: 7.2, 7.2b, 7.3, 7.4, 7.5, U.OxiDE, U.IPC, U.Screens

### Accessibility
Making pages usable with screen readers and other assistive tools.
Stages: U.A11y

### 3D in pages (not scheduled)
Ideas for showing 3D models in pages.
Stages: 9.1, 9.2, 9.3, 9.4

### Project infrastructure and the website
Testing, releases, measurements, documentation and the public site and server.
Stages: U.CI, U.Sites, U.Blog, U.Host, U.Bench, U.Ver, U.Docs, U.Hygiene

## Stages

| Stage | Name | Plain description |
|---|---|---|
| 0 | Visual test baseline | A set of reference pictures of rendered pages, so any change that alters how a page looks is noticed. |
| 1 | Drawing list | Pages are first turned into a list of drawing instructions, and only then painted by a terminal or other backend. |
| 2 | Fractional layout units | Layout uses fractions of a cell and real length units, and styles can differ per backend; rounded corners arrive. |
| 3a | Vector drawing in the browser | The server sends the drawing list to the browser, which paints shapes smoothly. |
| 3b | Paths and fractional layout over the wire | Free-form shapes and fractional positions are sent to the browser. |
| 3c | Screen reader structure | A hidden structure for web pages that lets screen readers describe the page. |
| 4 | Core engine split out | The part that parses, lays out and runs a page became a separate library that also builds for the browser and Android. |
| 5.0 | Speed instrumentation | Tools to measure how long a frame takes, and a baseline table of results. |
| 5.1 | First speed-ups | Faster text measurement, layout that only redoes what changed, and cheaper screen updates. |
| 5.2 | Graphics-card renderer | A renderer that draws pages with the graphics card, tested against reference pictures without opening a window. |
| 6 | Proportional text | Real fonts with proper text shaping, in the browser and the local mode, with the same result in both. |
| 7.1 | Local mode in the browser | The whole page engine runs in the browser, so a page keeps working without a server. |
| 7.2 | Software renderer for Linux screens | A renderer that paints pages into a plain pixel buffer, ready for a Linux screen without a desktop. |
| 7.6 | Media in every mode | Images, animations and diagrams behave the same in the terminal, browser and local mode, with one safe way to find files. |
| Showcase | OxiUI versions of the sites | The project's own websites also exist as OxiUI pages with tabs, accordions, drag and drop and animation. |
| Sites deploy | OxiUI site online | The OxiUI website is published as static files on a hosting service. |
| Terminal baseline | Terminal support | An SSH server, terminal capability detection, keyboard and mouse input, smooth updates, image support and flow control. |
| OxiDESK window features | Desktop-style windows in a page | Overlapping windows inside a page, drag and drop, docking, a taskbar, animations and a layout checker. |
| App Server | Application servers | Applications can receive clicks, push changes into a page, and sign users in; a music-control demo and a reader app use it. |
| 5.3 | Native desktop window | A separate desktop program with its own operating-system window and graphics-card drawing, no browser needed. Not the same as the window-like browser client. |
| 5.4 | Native input and sharp screens | Pointer, keyboard and resizing in the native window, with correct scaling on high-density screens. |
| 5.5 | Native local mode | The native window can run the page engine itself, without a server. |
| 5.6 | Free-form shapes and image textures | Shapes, images and video frames are drawn by the graphics-card renderer as well. |
| 5.7 | Accessibility and Raspberry Pi | Native accessibility support, and a test run on a Raspberry Pi 4 or 5. |
| U.Hover | Hover and pointer details | Elements can react when the mouse pointer rests on them, in the browser and in terminals, with finer dragging and placing the text cursor by clicking. |
| U.WebGPU | Faster browser painting | Faster text painting in the browser and, where available, drawing with the graphics card there too, after measuring first. |
| U.KernelDraw | Paint with a program's output | A page can show pictures computed by an OxiScript program on the graphics card, with a fallback for terminals. |
| 7.2b | Runner for Linux screens | A command that shows a page directly on a Linux screen without a desktop, reading keyboard, mouse and touch. |
| 7.3 | Android app | An Android app that shows OxiUI pages, first from a server and later with the engine bundled. |
| 7.4 | Touch and phone input | Pages can be used with a finger on a phone: touch taps and drags, the on-screen keyboard, and resizing when that keyboard appears. |
| 7.5 | Finish mobile and device work | Equality tests between server and local mode, documentation and recorded bundle sizes. |
| U.OxiDE | OxiDE desktop shell | A small desktop on the bare Linux screen: window switching, a launcher, notifications and system status. |
| U.IPC | Device connections | Talking to a local daemon over a socket, a serial line output and sensors that trigger page actions. |
| U.Idle | Sleep when idle | The engine stops waking up when nothing is happening, which saves battery in the browser and on devices. |
| U.S1 | Scripts in pages (page side) | The OxiUI half of running OxiScript inside pages, with identical behaviour on the server and in the browser. |
| U.Rive | Real Rive animations | Play real Rive animation files in the browser and local mode, using the official player. |
| U.Mix | Mixed server and browser pages | Each page can be drawn by the server or in the browser, and navigation switches between them smoothly. |
| U.Scroll | Scrolling boxes | A box can scroll on its own, and a chat-like view can stay at the bottom while new text arrives, unless the reader scrolled up. |
| U.Table | Tables | Done (development branch): a real table element whose columns line up, whose cells can be coloured one by one (for example pass/fail) and whose rows an app updates live; screen readers see a table. |
| U.Chart | Charts | Done (development branch): simple bar, line and sparkline charts drawn by OxiUI itself from app data, as characters in a terminal and as shapes in the GUI, with the numbers as a text fallback. |
| U.PatchOps | Faster live lists | Planned: an app can add lines to a list (a live log, a growing table, a chart series) or keep only the last ones, without sending the whole list again. |
| U.Panel | Dashboard polish | Planned: a full-window web page without the console frame, focus on the right element after a page loads, better text fields in the GUI, Page Up/Down over SSH, layouts that adapt to a phone, wrapping table cells and rows of buttons. |
| U.ChatDemo | AI chat demo | A chat with Gemini using your own API key: the key stays in your browser and the browser talks to Google directly. |
| U.Quirks | Settle odd behaviours | Decide, one by one, about small behaviours that tests currently pin down, instead of changing them silently. |
| U.Cpu | Remaining processor savings | A few more speed-ups on the processor side, each only after it is measured. |
| U.Damage | Redraw only what changed | Work out which rectangles of the screen changed, so slow displays and framebuffers redraw less. |
| U.Archaic | Old terminals | The same page shown on terminals from the 1970s to today: fewer colours, plain-ASCII frames, and on a dumb teletype a numbered menu you answer by typing a number. |
| U.Term | Terminal edge cases | Written decisions for the remaining terminal details, such as character widths and image handling. |
| U.A11y | Accessibility beyond the web | Decide how screen reader users on SSH and native windows get a structured view instead of plain text only. |
| U.Media | Media safety follow-ups | Safer handling of animations and diagrams, with size limits and sandboxing for untrusted files. |
| U.Stream | One stream for video, cameras and 3D | The server turns video, cameras and server-drawn 3D scenes into frames every screen can show, from a browser to a cheap wall panel. Video files already reach the browser this way; cameras, 3D scenes and other screens come next. |
| U.Mode | GUI by default in the browser | Planned: the browser opens pages in the graphical mode by default; the server decides which modes it offers. |
| U.Polyglot | OxiUI for every language | Planned: apps in any language talk to OxiUI through a documented protocol with small libraries for Python and TypeScript first, and page scripts may be written in any language that compiles to WebAssembly, under the same sandbox. OxiScript stays the default language; the OxiUI core no longer depends on it. Done together with the repository split. |
| U.Text | Better text | Real bold and italic fonts, proportional text in inputs and cursors, and finer scrolling. |
| U.Apps | More application support | Remember sessions of the music demo, improve the reader app, and a bridge to home automation. |
| U.Secure | Safer sign-in screens | An idea: sign-in and payment screens drawn by the server so no secrets reach the browser. |
| U.Screens | Networked screens | An idea: cheap small screens that show pages from a server over the network, once hardware is available. |
| 9.1 | 3D by server projection | An idea: the server flattens a 3D model to shapes, so even a terminal can show it coarsely. |
| 9.2 | 3D with meshes and camera | An idea: send a mesh once and the camera each frame to capable clients, or render on the server. |
| 9.3 | 3D with the graphics card | An idea: draw 3D in the browser's local mode and in the native window. |
| 9.4 | 3D from OxiScript | An idea: control 3D scenes and shaders from OxiScript programs. |
| U.CI | Automated checks | Tighter automated tests and release rules, so a tag for one project can never publish the other. |
| U.Sites | Websites and publishing | Finish the publishing setup for all three project sites and check their headers and speed. |
| U.Blog | OxiUI blog and the OxiUI view of the blogs | A separate OxiUI dev blog, posted at bigger changes, and a switch on every post of both blogs that shows the same post drawn with THTML and TCSS. |
| U.Host | Public demo server | A public server you can connect to with SSH and the browser, once it is running. |
| U.Bench | OxiUI measurements | Replace every unmeasured claim about memory, startup and speed with measured numbers. |
| U.Ver | Versions and releases | Decide how OxiUI is versioned, and create proper release tags and a changelog. |
| U.Docs | Documentation clean-up | Fix inconsistencies between documents and archive superseded ones. |
| U.Hygiene | Repository tidy-up | Remove old working copies and branches that are fully merged. |
