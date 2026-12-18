# OxiScript roadmap for visitors

<!-- This file is the plain-English version of `docs/roadmap/oxiscript.md` (the developer roadmap). The website's Roadmap page is built from both: the **status** of every stage comes from the developer roadmap, the **names, descriptions and groups** come from this file. When a stage is added to the developer roadmap, it needs a row here too, and in `public/pl/` (the Polish version); the site build fails otherwise. -->

OxiScript is a programming language that looks like TypeScript but is stricter: numbers have exact types, there are no exceptions, and every mistake has a stable error code with a suggested fix. Programs are compiled to WebAssembly, a compact code format that web browsers, servers and small devices can all run. The same program can run "live" while you edit it, or be compiled ahead of time for release.

## What works today

- The language itself: parser, formatter, type checker, and a compiler that turns programs into WebAssembly.
- The `oxi` command line tool (`check`, `fmt`, `run`, `build`, `explain`, `new`) and a VS Code extension with error messages, quick fixes and format on save.
- A runtime that runs programs in a sandbox with limits on time and memory.
- A standard library with maths, strings, arrays, results, maps and sets.
- A website with a playground where you can check, format and run code in your browser.
- Small OxiScript programs inside OxiUI pages (`<script lang="oxs">`).
- Optimised compilation, on by default (fewer reference-count operations), and a first native path: OxiScript to WebAssembly to C to a native program on the host. Speed numbers are preliminary and come from the OxiPerf benchmarks in the repository.
- Importing a few bundled Rust libraries (regex, miniz, json) with `rust:`, only when the user opts in (`oxi.toml`, `@rust` or `rust="..."` on a page script); the operator of a server can forbid them for every page.
- Programs that ask for resources: `@limits` or `[limits]` states the fuel and memory a program needs, and the host decides whether to grant it.
- Drawing: `host:canvas` gives programs a small 2D canvas (shown in the playground and, as a `<canvas>` element, in OxiUI pages).
- A course (two new courses are being written; the old one stays until they are ready) and a dev blog on this website.

## What comes next

- Faster programs: less memory bookkeeping, and a weekly lab for safe speed-up ideas.
- Better tools: an editor server for more editors, live reload, and a test runner for properties of your code.
- Running on small devices, starting with one ESP32 board that has a touch screen.
- Using several processor cores and the graphics card for heavy computations.
- More course lessons, and the remaining parts of the Rust-library import.

## How far to trust this

These are young projects and nothing here is guaranteed before version 1.0. The work is done by AI agents under the supervision of one owner. After every finished stage, a separate adversarial agent (the "BAD ACTOR") tries to break it, and what it finds is fixed before the stage is accepted. Dates and order can change; a stage marked "done" has been merged and tested.

## Groups

### The language and its compiler
The core that turns OxiScript text into running programs.
Stages: 8.C, 8.P, 8.T, 8.G, 8.L, 8.HX, 8.2a, 8.Fix, 8.Widen, 8.Lim, 8.Spec, 8.IR2

### Runtime, memory and standard library
Running programs safely, managing memory, and the built-in functions.
Stages: 8.R, 8.M, 8.M-link, 8.Std, 8.Std2

### Making programs fast
Measuring speed and making programs quicker without changing what they do.
Stages: 8.0, 8.Perf, 8.Lab, 8.Bench, 8.2b, 8.2c

### Tools for developers
The command line, editor support and testing tools.
Stages: 8.D0, 8.Run, 8.Rel, 8.S2, 8.D1, 8.D2, 8.S4a, 8.S4b, 8.S4c, 8.S4d, 8.Mig, 8.TS, 8.Pub, 8.Sec, 8.Lim2, 8.Msg, 8.Fuzz

### Working with OxiUI and other code
Using OxiScript inside OxiUI pages and calling code written in other languages.
Stages: 8.S1, 8.S1b, 8.N, 8.Dom

### Parallel computing and graphics cards
Using SIMD (one instruction on several numbers at once), several cores and the GPU.
Stages: 8.3a, 8.3b, 8.3c, 8.3d, 8.3e, 8.3f, 8.4a, 8.4, 8.Capsule, 8.Direct

### Running on small devices
Putting OxiScript on cheap boards with little memory.
Stages: 8.S3, 8.S3w, 8.Mem

### Website, course and community
The website, the lessons, and tests of how well AI agents can use the language.
Stages: 8.W1, 8.Id, 8.W2, 8.Draw, 8.W2d, 8.W3, 8.Blog, 8.S5, 8.Self, 8.IO, 8.OB

### Safety and later ideas
Work for software where mistakes are costly, and ideas that may or may not be built.
Stages: 8.5, 8.6, 8.Repo

## Stages

| Stage | Name | Plain description |
|---|---|---|
| 8.C | Language contracts | The written rules of the language: grammar, how values are laid out in memory, how programs talk to their host, and a registry of error codes. |
| 8.P | Parser and formatter | Reads OxiScript source text, recovers from mistakes to keep reporting errors, and formats code in one canonical style. |
| 8.R | Safe runtime | Runs compiled programs in a sandbox with limits on time and memory, and lets a program be swapped for a new version while it runs. |
| 8.M | Memory manager | Counts references to objects, frees them when unused, and collects reference cycles. |
| 8.T | Type checker | A strict checker that catches wrong types, missing cases in a switch and other mistakes before the program runs. |
| 8.G | Code generator | Turns the compiler's internal form into WebAssembly and validates it. |
| 8.L | Lowering | Translates checked programs into the compiler's internal form, so a source file can be compiled all the way to WebAssembly. |
| 8.D0 | First developer kit | The `oxi` command line tool, a VS Code extension, a JSON format for machine-readable errors and guides written for AI agents. |
| 8.W1 | First website | The OxiScript and OxiUI sites with a playground that checks and formats code, in Polish and English. |
| 8.Run | Run and build | `oxi run` and `oxi build` work from the command line, and the playground runs programs in the browser with limits. |
| 8.Id | Site identity | Colours, logo and the axolotl mascot for the sites. |
| 8.HX | Host exports | A clear rule for which functions a program offers to the outside world, and an error when a signature cannot cross that boundary. |
| 8.Rel | First release | Version 0.0.1 of everything, with a changelog and a version check in the build. |
| 8.2a | Build targets | Programs can be built for small devices, the web or servers, and each target only allows what it can run. |
| 8.M-link | Memory manager linked in | Every program now carries the real memory manager, so text from decimal numbers and cleaning up reference cycles work. |
| 8.Std | Standard library | Maths, strings, arrays, results, maps and sets that behave identically on every target. |
| 8.Std2 | Standard library: everyday formats | JSON, CSV, regular expressions, dates, base64 and hex, and seeded random numbers, built into the language's own library and working the same on every target. |
| 8.Perf | Less memory bookkeeping | Faster programs by skipping reference counting that is not needed and by speeding up memory allocation. |
| 8.Lab | Speedup lab | A weekly pipeline that researches speed-up tricks and ships each one as an experimental switch, only if results stay identical. |
| 8.Mig | Migrate from TypeScript | A tool that converts TypeScript code into OxiScript with the help of an AI agent. |
| 8.TS | Export to TypeScript | Typed `.d.ts` files so TypeScript can call an OxiScript program compiled to WebAssembly, and a readable TypeScript export that keeps OxiScript's number and value rules through a small runtime library. |
| 8.Fix | Language fixes | Known small defects of the language and compiler closed with tests. |
| 8.Widen | Safe number widening | A smaller number type is accepted where a larger one is expected when no value can be lost, so fewer manual conversions are needed. |
| 8.Lim | Asking for more resources | A program can say how much computing time and memory it needs; whoever runs it decides whether to allow it, and can switch the step limit off for trusted programs. |
| 8.Spec | Spec and docs repair | Documentation and specification inconsistencies found in earlier stages are corrected. |
| 8.IR2 | OxiIR v2 | A new version of the compiler's inner language (OxiIR) that knows how long each value lives, where an async function pauses, and which facts the compiler has proven. Done on the development branch (2026-12-18): seven slices and an attack round; programs keep the same results, the interpreter runs several of them faster. |
| 8.Sec | Security hardening | Fixes for weaknesses found by attack reviews, such as unsafe characters in error messages. |
| 8.Lim2 | Measured limits with a warning | Measure a program on typical data, get suggested limits, and receive a warning before a limit stops it; the host decides how to deliver the warning (for example by e-mail). |
| 8.Msg | Compiler messages in Polish | Error messages of the compiler shown in Polish on the Polish site, playground and course; the tools keep English. |
| 8.Fuzz | Coverage-guided fuzzing | Every night the parsers, the checker and the file readers are fed millions of automatically evolved inputs, and any crash or hang found is fixed and kept as a test. |
| 8.0 | Measurement spike | Measures compile speed, runtime overhead and size on a PC first and on a small board later, before decisions rest on guesses. |
| 8.S1 | Scripts inside OxiUI pages | A page can contain a small OxiScript program that handles clicks and keeps state, on the server or in the browser. |
| 8.S1b | Talk to the page's app | Lets a script on a page send requests to the application server behind that page, and nowhere else. |
| 8.S2 | Editor server | One language server so any editor gets errors, hover help, go to definition, rename and hints. |
| 8.D1 | Developer kit 1 | Live reload into a browser simulator, a server so AI agents can use the tools, a project scaffolder and a first-fifteen-minutes walkthrough. |
| 8.D2 | Developer kit 2 | A test runner, a debugger, a documentation generator and a catalogue of libraries. |
| 8.S4a | Property tests | Write a rule that must always hold (a law) and the tool tests it with many generated inputs and shrinks failures. |
| 8.S4b | Placement report | A report that says where each part of your program runs and why it was or was not sped up, with stable reason codes. |
| 8.S4c | Bug patterns | The compiler searches your program for known bug shapes, learned from bugs found in the project itself. |
| 8.S4d | Laws as a contract with an AI | You say what you want in plain words; an AI writes the code with laws, explains each law back in plain language and asks whether it understood you; you approve the rules, not the code, and the tool checks the code against them. |
| 8.N | Use Rust libraries | Import libraries written in Rust and call them from OxiScript, with generated bindings. |
| 8.Bench | Speed benchmarks | A harness that measures how fast OxiScript programs run, and compares them to other languages. |
| 8.2b | Release builds | Compiles programs ahead of time to machine code, or to C for tiny boards, instead of interpreting them. |
| 8.2c | Strict profiles | Optional rule sets, such as "real time" or "safety", that forbid constructs which could be slow or unpredictable. |
| 8.3a | Explicit SIMD | Types that let you work on several numbers with one instruction, with a plain fallback where it is not available. |
| 8.3b | Automatic SIMD | The compiler turns simple loops into SIMD code by itself and tells you when it could not. |
| 8.3c | GPU compute context | The shared graphics card layer learns to run general computations, not only drawing. |
| 8.3d | One source for CPU and GPU | Write a function once and run it on the processor or on the graphics card. |
| 8.3e | GPU toolkit and AI demo | Low-level graphics card access for experts, tensor maths and a demo that trains a small neural network live. |
| 8.3f | JSON on the graphics card | Large batches of JSON are read on the graphics card, small ones on the processor; you can choose, or let the language decide by the size of the data. |
| 8.Direct | Native code without the detour | A second way to native code that keeps what the compiler knows (which arrays cannot overlap, which accesses are safe), so some loops may become faster. Planned and not measured yet. |
| 8.S3 | First board: ESP32 | Flash a program to a small ESP32 board with a touch screen in one command, with instant previews in the browser. |
| 8.S3w | Flash from the browser | Install a program onto a board straight from a web page. |
| 8.Mem | Small-memory measurements | Measures memory use and startup time on very small machines, so claims about small devices rest on numbers. |
| 8.S5 | Real-program shakedown | Port many real open source programs to OxiScript to find rough edges in the language and library. |
| 8.Self | Compiler written in OxiScript | Planned: the compiler is translated into OxiScript itself and must produce exactly the same output as the original, the classic sign of a mature language. |
| 8.IO | Files, processes and network | Planned: programs can work with files, run allowed commands and serve on the network, only with permissions the user grants when running them. |
| 8.W2 | Playground lessons | Interactive lessons and the first three course levels in the browser, with graded exercises. |
| 8.Draw | Drawing from OxiScript | Programs can draw shapes and animations: the same code draws in the browser, in a terminal and later on a device screen. |
| 8.W2d | Course with drawing | The first course levels again, now with pictures: a turtle, a bouncing ball and a small game. |
| 8.W3 | Advanced course | Course levels on apps, devices and performance, and OxiScript driving a live OxiUI page. |
| 8.Blog | Developer blog | A blog on the site where only the owner and the lead agent post, each under their own name. |
| 8.Pub | Publish the VS Code extension | Publish the extension to the public extension stores after testing it in a real VS Code window. |
| 8.OB | Agent usability benchmark | A test that measures how well AI agents write correct OxiScript, with results published only after they are frozen. |
| 8.4a | Async design | A written design for asynchronous programming, before the compiler's internals harden around it. |
| 8.4 | Concurrency | Tasks and isolated workers that run in parallel and send each other messages. |
| 8.Capsule | OxiCapsule | Code in any language (C, Rust, Zig, Lua, JavaScript, Python) sealed in a capsule with its own memory, talking to the program only through channels and only with the permissions it is given. |
| 8.5 | Safety profile | Stronger checks and a package of evidence for software where mistakes are costly. |
| 8.6 | Exception support in WebAssembly | An optional use of WebAssembly's own exception feature for libraries that need it, while keeping the Result type. |
| 8.Dom | Browser page access | Optional, controlled access to the browser's page structure for browser-native apps. |
| 8.Repo | Own repository | OxiScript moves into its own repository with its history and becomes fully independent: a general-purpose language that needs nothing from OxiUI. OxiUI keeps it as the default language, through a small adapter, and gains support for other languages at the same time. |

## Wave log

The work is done in "slices", one at a time. For each slice the table shows how long the agents needed to build it, how long the adversarial review took, how long the fixes took, and how many problems the review found. These are real wall-clock measurements, not estimates, and they exclude pauses caused by usage limits. "Not recorded" means that slice was not timed. The log also shows that every slice had problems to fix before it was accepted.
