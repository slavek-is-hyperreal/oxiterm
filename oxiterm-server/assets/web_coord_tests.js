// Web coordinate round-trip tests — injected into index.html's module ONLY when the
// server runs with OXITERM_WEB_TEST set. Never shipped to real users.
//
// The app renders grid cell `c` at CSS pixel `origin + c*cell`, and maps a pointer back
// to a 1-based column with clientXToCol(). These tests lock that contract: mapping must be
// the exact inverse of the positioning (floor semantics, no drift toward the right edge),
// and the pointer handlers must map using the TRUE rendered cell size (cellW/cellH), not
// the raw font metric — the mismatch that made right-aligned labels un-clickable.
(function () {
  const results = [];
  const ok = (name) => results.push({ name, pass: true });
  const fail = (name, msg) => results.push({ name, pass: false, msg });
  const assert = (cond, name, msg) => (cond ? ok(name) : fail(name, msg || "assertion failed"));

  // 1. Any pointer landing INSIDE the rendered span of grid cell `c`
  //    (`origin + c*cell` .. `origin + (c+1)*cell`) maps to 1-based column `c+1` — with no
  //    drift across the full row. Covers fractional cell sizes (where the DPR-rounding bug
  //    lived) and offset origins. The exact integer boundary `origin + c*cell` is a
  //    measure-zero point where floating-point division may tip either way, so we sample
  //    strictly interior fractions rather than the edge itself.
  const cells = [8, 8.4, 8.5, 8.6, 9, 9.5, 9.6, 10, 10.5, 16];
  const origins = [0, 7, 40.25];
  const fracs = [0.02, 0.25, 0.5, 0.75, 0.98];
  let samples = 0;
  for (const cw of cells) {
    for (const origin of origins) {
      for (let c = 0; c <= 200; c++) {
        for (const f of fracs) {
          samples++;
          const px = origin + (c + f) * cw;
          const got = clientXToCol(px, origin, cw);
          if (got !== c + 1) fail(`col cw=${cw} origin=${origin} c=${c} f=${f}`, `got ${got}, expected ${c + 1}`);
        }
      }
    }
  }
  ok(`clientXToCol maps every in-cell sample to the right column (${samples} samples)`);

  // Rows use the identical formula on the Y axis.
  assert(clientYToRow(40 + 3 * 18, 40, 18) === 4, "clientYToRow basic", "row mapping off");

  // 2. Monotonic, no gaps: consecutive cells map to consecutive columns.
  {
    const cw = 8.6, origin = 12;
    let good = true;
    for (let c = 0; c < 300; c++) {
      if (clientXToCol(origin + c * cw + cw / 2, origin, cw) !== c + 1) { good = false; break; }
    }
    assert(good, "columns are monotonic & gap-free across the row", "found a gap/duplicate column");
  }

  // 3. Handlers must map with the true rendered cell size (cellW/cellH), NOT charWidth.
  //    Guards against reintroducing the font-metric mismatch that caused click drift.
  const src = onMouseDown.toString() + onMouseUp.toString() + onWheel.toString();
  assert(src.includes("clientXToCol") && src.includes("clientYToRow"),
    "pointer handlers use the shared mapping helpers", "a handler maps coordinates inline");
  assert(src.includes("cellW") && src.includes("cellH"),
    "pointer handlers map via the rendered cell size (cellW/cellH)", "a handler still uses a raw metric");
  assert(!/\/\s*charWidth\b|\/\s*charHeight\b/.test(src),
    "pointer handlers do NOT divide by the raw font metric (charWidth/charHeight)",
    "a handler divides by charWidth/charHeight — clicks will drift");

  // 4. Fractional pointer (0x03, Phase 6.5): px / on-screen cell size, the exact inverse of
  //    the painter's `origin + x * cell`, and consistent with the 1-based cell mapping.
  {
    let good = true;
    for (const cw of cells) {
      for (const origin of origins) {
        for (let c = 0; c <= 200; c++) {
          for (const f of fracs) {
            const px = origin + (c + f) * cw;
            const x = clientXToCell(px, origin, cw);
            if (Math.abs(x - (c + f)) > 1e-9 || Math.floor(x) + 1 !== clientXToCol(px, origin, cw)) good = false;
          }
        }
      }
    }
    assert(good, "clientXToCell is the fractional inverse of the cell mapping", "fractional pointer drifts from the cell mapping");
    assert(clientYToCell(40 + 2.5 * 18, 40, 18) === 2.5, "clientYToCell basic", "fractional row off");

    // Wire layout: [0x03, x:f32le, y:f32le, button, action, flags].
    const saved = currentSocket;
    const sent = [];
    currentSocket = { readyState: WebSocket.OPEN, send: (b) => sent.push(new Uint8Array(b)) };
    try {
      sendPointerEvent(12.25, 3.5, 1, 1, true, false, true);
    } finally {
      currentSocket = saved;
    }
    const m = sent[0];
    const dv = m && new DataView(m.buffer, m.byteOffset, m.byteLength);
    assert(m && m.length === 12 && m[0] === 0x03 && dv.getFloat32(1, true) === 12.25 && dv.getFloat32(5, true) === 3.5 &&
      m[9] === 1 && m[10] === 1 && m[11] === 5, "sendPointerEvent encodes 0x03 x:f32 y:f32 button action flags",
      "bad 0x03 layout: " + (m ? Array.from(m).join(",") : "nothing sent"));
    assert(onMouseDown.toString().includes("sendPointer(") && onWheel.toString().includes("sendPointer("),
      "GUI pointer handlers go through sendPointer", "a handler still sends 0x02 directly");
    assert(onMouseMove.toString().includes("sendPointer(") && !onMouseMove.toString().startsWith("function onMouseMove(e) {\n            if (!isMouseDown"),
      "onMouseMove sends hover moves even when no button is pressed", "onMouseMove still gates on isMouseDown");
    assert(typeof onMouseLeave === "function",
      "onMouseLeave handler exists to clear hover on canvas exit", "missing onMouseLeave");
    assert(activateA11yNode.toString().includes("sendPointerEvent") && !activateA11yNode.toString().includes("sendMouseEvent"),
      "the ARIA-mirror click sends the exact centre as a 0x03 pointer", "activateA11yNode still uses 0x02");
  }

  // 5. Touch, virtual keyboard and visualViewport (Stage 7.4).
  {
    // A touch maps through the same helpers as a mouse: fractional (0x03) and 1-based cell (0x02).
    let good = true;
    for (const cw of cells) {
      for (const origin of origins) {
        for (let c = 0; c <= 120; c++) {
          for (const f of fracs) {
            const px = origin + (c + f) * cw, py = origin + (c + f) * 18;
            const r = touchToCoords({ clientX: px, clientY: py }, { left: origin, top: origin }, cw, 18);
            if (Math.abs(r.x - (c + f)) > 1e-9 || Math.abs(r.y - (c + f)) > 1e-9 || r.col !== c + 1 || r.row !== c + 1) good = false;
          }
        }
      }
    }
    assert(good, "touchToCoords equals the mouse mapping (fractional and 1-based cell)", "touch coordinates drift from the mouse mapping");
    const tsrc = onTouchStart.toString() + onTouchMove.toString() + onTouchEnd.toString() + sendTouchPointer.toString();
    assert(tsrc.includes("touchToCoords") && tsrc.includes("cellW") && !/charWidth|charHeight/.test(tsrc),
      "touch handlers map via touchToCoords and the rendered cell size", "a touch handler uses a raw metric");
    assert(onTouchStart.toString().includes("preventDefault") && onTouchEnd.toString().includes("preventDefault"),
      "touchstart/touchend suppress the synthesized mouse events", "a tap would also arrive as a mouse click");

    // Wire: a tap sends press + release of button 0 at the touched cell when the finger lifts (nothing
    // on touchstart); a swipe sends wheel notches only; a cancel without a press sends nothing.
    const saved = currentSocket, savedCw = cellW, savedCh = cellH, savedRect = canvas.getBoundingClientRect;
    const sent = [];
    currentSocket = { readyState: WebSocket.OPEN, send: (b) => sent.push(new Uint8Array(b)) };
    cellW = 10; cellH = 20;
    canvas.getBoundingClientRect = () => ({ left: 100, top: 50 });
    const mark = [];
    try {
      const tap = (id, x, y) => ({ preventDefault() {}, changedTouches: [{ identifier: id, clientX: x, clientY: y }] });
      onTouchStart(tap(7, 135, 110));   // col 4, row 4 (1-based), cell (3.5, 3.0)
      mark.push(sent.length);           // 0: the touch start sent nothing
      onTouchStart(tap(8, 500, 500));   // a second finger is ignored
      onTouchEnd(tap(8, 500, 500));     // ... including its release
      onTouchMove(tap(7, 137, 112));    // inside the slop: still a tap
      onTouchEnd(tap(7, 137, 112));
      mark.push(sent.length);           // 3: press, release, off-grid move
      onTouchStart(tap(9, 100, 50));
      onTouchCancel({ changedTouches: [{ identifier: 9 }] });
      mark.push(sent.length);           // 3: a cancelled pending touch sends nothing
      // swipe: finger up 130 px with a 60 px notch (3 rows * 20) = 2 notches down, then 70 px back = 1 up
      onTouchStart(tap(10, 135, 300));
      onTouchMove(tap(10, 135, 170));
      onTouchMove(tap(10, 135, 240));
      onTouchEnd(tap(10, 135, 240));
      mark.push(sent.length);           // 3 + 3
    } finally {
      currentSocket = saved; cellW = savedCw; cellH = savedCh; canvas.getBoundingClientRect = savedRect;
    }
    const gui = typeof guiMode !== "undefined" && guiMode;
    const dec = (m) => gui
      ? { x: new DataView(m.buffer, m.byteOffset).getFloat32(1, true), y: new DataView(m.buffer, m.byteOffset).getFloat32(5, true), b: m[9], a: m[10] }
      : { x: m[1] | (m[2] << 8), y: m[3] | (m[4] << 8), b: m[5], a: m[6] };
    const ev = sent.map(dec);
    assert(mark[0] === 0 && mark[1] === 3 && mark[2] === 3 && ev[0].a === 0 && ev[1].a === 1 && ev[0].b === 0 && ev[1].b === 0 &&
      (gui ? ev[0].x === 3.5 && ev[0].y === 3 : ev[0].x === 4 && ev[0].y === 4) &&
      ev[2].a === 2 && ev[2].b === 5 && (gui ? ev[2].x === -1 : ev[2].x === 65535),
      "a tap sends press, release, then an off-grid move when the finger lifts; a second finger is ignored; a cancel sends nothing",
      "touch wire events: " + JSON.stringify({ mark, ev }));
    assert(mark[3] === 6 && ev[3].b === 4 && ev[4].b === 4 && ev[5].b === 3 && ev[3].a === 0 && ev.slice(3).every((e) => e.a === 0) &&
      (gui ? ev[3].x === 3.5 && ev[3].y === 12.5 : ev[3].x === 4 && ev[3].y === 13),
      "a swipe sends wheel notches (finger up = WheelDown, 3 rows per notch) at the touch start and never a press",
      "touch scroll wire events: " + JSON.stringify(ev.slice(3)));
    assert(JSON.stringify(touchScrollNotches(130, 60, 6)) === '{"notches":2,"acc":10}' &&
      JSON.stringify(touchScrollNotches(-70, 60, 6)) === '{"notches":-1,"acc":-10}' &&
      touchScrollNotches(1e6, 60, 6).notches === 6 && touchScrollNotches(5, 0, 6).notches === 0,
      "touchScrollNotches: one notch per step, signed, capped", "bad notch maths");
    assert(normalizePagePath("reference/../reference/../demos/../demos/input.thtml") === "demos/input.thtml" &&
      normalizePagePath("demos/../features.thtml") === "features.thtml" && normalizePagePath("./a//b.thtml") === "a/b.thtml" &&
      normalizePagePath("../x") === null && normalizePagePath("a/../../x") === null && normalizePagePath("/x") === null &&
      normalizePagePath("") === null && normalizePagePath("a/..") === null,
      "normalizePagePath resolves .. and refuses an escape above the root", "bad normalizePagePath");
    {
      const fs = [{ x: 2, y: 5, w: 40, h: 3, focus: false }, { x: 2, y: 12, w: 40, h: 3, focus: true }];
      assert(textFieldAt(fs, 5.5, 6.9) === fs[0] && textFieldAt(fs, 5, 12) === fs[1] && textFieldAt(fs, 5, 8) === null && textFieldAt(fs, 42, 6) === null && textFieldAt([], 1, 1) === null,
        "a tap is hit-tested against every text field, not only the focused one", "bad textFieldAt");
      assert(onTouchEnd.toString().includes("tapImeFocus") && tapImeFocus.toString().includes("focusImeAt") && tapImeFocus.toString().includes("textFieldAt"),
        "a tap focuses the IME bridge synchronously inside the touchend handler", "touchend does not focus the IME");
    }

    // Virtual keyboard: committed text goes through imeTextToCodepoints (drops PUA/non-chars) and 0x04.
    assert(JSON.stringify(imeTextToCodepoints("aż")) === JSON.stringify([97, 0x17c]), "IME text maps to code points", "bad code points");
    assert(JSON.stringify(imeTextToCodepoints("a😀")) === JSON.stringify([97, 0x1f600]), "astral characters arrive whole", "astral split");
    assert(JSON.stringify(imeTextToCodepoints("x\ny\r\u0007\u007f\uf701\uf72e")) === JSON.stringify([120, 13, 121, 13]),
      "line breaks become Enter, control and PUA characters are dropped", "bad control/PUA handling");
    {
      const saved = currentSocket;
      const sent = [];
      currentSocket = { readyState: WebSocket.OPEN, send: (b) => sent.push(new Uint8Array(b)) };
      try {
        sendImeText("hello");
      } finally {
        currentSocket = saved;
      }
      assert(sent.length === 1 && sent[0][0] === 0x04 && new TextDecoder().decode(sent[0].subarray(1)) === "hello",
        "sendImeText sends committed text as one 0x04 UTF-8 frame", "bad 0x04 frame");
    }
    // The sentinel makes Backspace on an empty field visible (GBoard reports nothing otherwise).
    const S = IME_SENTINEL;
    const dj = (v) => JSON.stringify(imeDiff(v));
    assert(dj(S) === '{"backspaces":0,"text":""}' && dj(S + "ab") === '{"backspaces":0,"text":"ab"}' &&
      dj("") === '{"backspaces":1,"text":""}' && dj("x") === '{"backspaces":1,"text":"x"}',
      "imeDiff: typed text, Backspace by sentinel removal", "bad imeDiff: " + [dj(S), dj(S + "ab"), dj(""), dj("x")].join(" "));
    assert(onImeInput.toString().includes("Composition") && onImeInput.toString().includes("resetImeValue"),
      "composition-typed inputs are skipped and the sentinel is restored", "onImeInput lost its composition guard");
    assert(isImeComposingKey({ isComposing: true }) && isImeComposingKey({ keyCode: 229 }) && !isImeComposingKey({ keyCode: 65 }),
      "composition keydowns are left to compositionend", "composition key detection");

    // visualViewport: the keyboard shrinks the visual viewport only; no change = no override.
    assert(visualViewportVars(400, 800, null) === null && visualViewportVars(400, 800, { width: 400, height: 800, offsetTop: 0, offsetLeft: 0 }) === null,
      "no visualViewport override while it equals the window", "spurious override");
    const kb = visualViewportVars(400, 800, { width: 400, height: 480.4, offsetTop: 12, offsetLeft: 0 });
    assert(kb && kb.width === "400px" && kb.height === "480px" && kb.top === 12,
      "an open virtual keyboard pins the window to the visual viewport", "bad keyboard viewport: " + JSON.stringify(kb));
    assert(effectiveViewportSize(400, 800, { width: 0, height: 0 }).height === 800 && effectiveViewportSize(400, 800, undefined).width === 400,
      "an invalid visualViewport falls back to the window size", "bad fallback");
    assert(typeof focusImeAt === "function" && typeof onVisualViewportChange === "function",
      "IME bridge and visualViewport handlers are defined", "missing handler");
  }

  // 6. Media viewport clipping (0x21 tail "c" and CSS clip-path).
  {
    assert(mediaClipPath(2, 20, 16, 8, { x: 0, y: 0, w: 80, h: 23 }, 10, 20) === "inset(0px 0px 100px 0px)",
      "mediaClipPath clips bottom overflow above the scroll status bar",
      "got: " + mediaClipPath(2, 20, 16, 8, { x: 0, y: 0, w: 80, h: 23 }, 10, 20));
    assert(mediaClipPath(2, -2, 16, 8, { x: 0, y: 3, w: 80, h: 20 }, 10, 20) === "inset(100px 0px 0px 0px)",
      "mediaClipPath clips top overflow under a fixed header",
      "got: " + mediaClipPath(2, -2, 16, 8, { x: 0, y: 3, w: 80, h: 20 }, 10, 20));
    assert(mediaClipPath(2, 4, 16, 8, { x: 0, y: 0, w: 80, h: 23 }, 10, 20) === "",
      "mediaClipPath is empty when element is fully inside the clip rect", "unexpected inset");
    assert(mediaClipPath(-1, -1, 40, 26, { x: 1, y: 2, w: 37, h: 20 }, 10, 20) === "inset(60px 10px 60px 20px)",
      "mediaClipPath clips all four edges inside a scroll box",
      "got: " + mediaClipPath(-1, -1, 40, 26, { x: 1, y: 2, w: 37, h: 20 }, 10, 20));
    assert(mediaClipPath(2, 20, 16, 8, null, 10, 20) === "",
      "mediaClipPath is empty when clip is null (older server fallback)", "unexpected inset");

    const mk0x21 = (keyBytes, col, row, w, h, tailStr) => {
      const tb = tailStr ? new TextEncoder().encode(tailStr) : new Uint8Array(0);
      const b = new Uint8Array(17 + tb.length);
      const dv = new DataView(b.buffer);
      b[0] = 0x21;
      b.set(keyBytes, 1);
      dv.setInt16(9, col, true);
      dv.setInt16(11, row, true);
      dv.setUint16(13, w, true);
      dv.setUint16(15, h, true);
      b.set(tb, 17);
      return b;
    };

    // Tail parsing & Rive R-01 compatibility.
    const tPlain = mk0x21(new Uint8Array(8), 2, 20, 16, 8, "");
    const tClip = mk0x21(new Uint8Array(8), 2, 20, 16, 8, '{"c":[0,0,80,23]}');
    const tRiveDefaultClip = mk0x21(new Uint8Array(8), 2, 20, 16, 8, '{"r":1,"c":[0,0,80,23]}');
    const tRiveFull = mk0x21(new Uint8Array(8), 2, 20, 16, 8, '{"s":"Switch","c":[0,2,80,21]}');
    assert(parseMediaTail(tPlain, 17) === null && parseMediaClip(null) === null,
      "legacy 17-byte 0x21 has no tail and no clip", "bad legacy 0x21 parse");
    const cOnly = parseMediaTail(tClip, 17);
    assert(JSON.stringify(parseMediaClip(cOnly)) === '{"x":0,"y":0,"w":80,"h":23}' && !isRiveTail(cOnly),
      "clip-only JSON tail parses clip and does not satisfy the Rive playback guard", "bad clip-only tail");
    const rDef = parseMediaTail(tRiveDefaultClip, 17);
    assert(isRiveTail(rDef) && JSON.stringify(parseMediaClip(rDef)) === '{"x":0,"y":0,"w":80,"h":23}',
      "clipped default Rive tail preserves both Rive flag and clip", "bad default rive clip tail");
    const rFull = parseMediaTail(tRiveFull, 17);
    assert(isRiveTail(rFull) && rFull.s === "Switch" && JSON.stringify(parseMediaClip(rFull)) === '{"x":0,"y":2,"w":80,"h":21}',
      "clipped Rive tail preserves playback config and clip", "bad rive clip tail");

    // Dispatching 0x21 and calling repositionMedia() updates clipPath with the active cell size.
    const keyBytes = new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]);
    const hash = mediaKey(keyBytes, 0);
    const savedCw = cellW, savedCh = cellH, savedActive = activeMedia;
    mediaCache[hash] = { url: "blob:clip-test", type: "image/png", json: null };
    activeMedia = [];
    cellW = 10; cellH = 20;
    try {
      const msg = mk0x21(keyBytes, 4, 19, 16, 8, '{"c":[0,0,80,23]}');
      onMessage({ data: msg.buffer });
      const st = activeMedia[0] && activeMedia[0].element.style;
      assert(activeMedia.length === 1 && (st.clipPath === "inset(0px 0px 80px 0px)" || (st.cssText && /clip-path:\s*inset\(0px 0px 80px 0px\)/.test(st.cssText))),
        "0x21 message with clip sets clip-path: inset(...) on the media element",
        "cssText was: " + (st && st.cssText));
      cellW = 12; cellH = 24;
      repositionMedia();
      assert(activeMedia[0].element.style.clipPath === "inset(0px 0px 96px 0px)",
        "repositionMedia recomputes clipPath using the new cell dimensions",
        "clipPath was: " + activeMedia[0].element.style.clipPath);
      // Soft clear + unclipped 0x21 reuses the pooled element and removes clip-path.
      onMessage({ data: new Uint8Array([0x21]).buffer });
      onMessage({ data: mk0x21(keyBytes, 4, 5, 16, 8, "").buffer });
      assert(activeMedia.length === 1 && !activeMedia[0].clip &&
        !/clip-path\s*:/.test(activeMedia[0].element.style.cssText || ""),
        "soft-clear + unclipped 0x21 clears clip-path on pooled element",
        "cssText was: " + (activeMedia[0] && activeMedia[0].element.style.cssText));
    } finally {
      for (const m of activeMedia) { if (m.element && m.element.remove) m.element.remove(); }
      delete mediaCache[hash];
      activeMedia = savedActive;
      cellW = savedCw;
      cellH = savedCh;
    }
  }

  // ── Parameters of the page's address: `session` is dropped, `act` is six digits exactly ──
  {
    const T = (q) => { const r = takeLinkParams(q); return JSON.stringify([r.act, r.params.toString(), r.changed]); };
    const cases = [
      ["", null, "", false],
      ["?page=a.thtml&gui=1", null, "page=a.thtml&gui=1", false],
      ["?session=abc&page=a.thtml", null, "page=a.thtml", true],
      ["?session=abc&session=def", null, "", true],
      ["?act=012345&page=a.thtml", "012345", "page=a.thtml", true],
      ["?act=1234567", null, "", true],
      ["?act=12345", null, "", true],
      ["?act=12a456", null, "", true],
      ["?act=%20123456", null, "", true],
      ["?act=123456%0A", null, "", true],
      ["?act=%D9%A1%D9%A2%D9%A3%D9%A4%D9%A5%D9%A6", null, "", true],
      ["?act=123456&act=123456", null, "", true],
      ["?act=123456&act=", null, "", true],
      ["?ACT=123456", null, "ACT=123456", false],
      // a number needs a session on the server, so local mode gives way to the thin GUI client
      ["?local=1&act=123456", "123456", "gui=1", true],
      ["?local=1&act=x", null, "local=1", true],
    ];
    for (const [q, act, rest, changed] of cases) {
      const got = T(q), want = JSON.stringify([act, rest, changed]);
      assert(got === want, `takeLinkParams(${q})`, `${got} != ${want}`);
    }
  }

  // Report: console, a page banner, and a global for any automated harness.
  const failed = results.filter((r) => !r.pass);
  window.__OXITERM_WEB_TEST_RESULT__ = { passed: results.length - failed.length, failed: failed.length, results };
  const tag = failed.length ? "%c✕ WEB COORD TESTS FAILED" : "%c✓ WEB COORD TESTS PASSED";
  console.log(tag, `color:#fff;background:${failed.length ? "#b91c1c" : "#15803d"};padding:2px 6px;border-radius:3px`,
    `(${results.length - failed.length}/${results.length})`);
  failed.forEach((f) => console.error("  ✕", f.name, "—", f.msg));

  try {
    const b = document.createElement("div");
    b.style.cssText =
      "position:fixed;top:0;left:0;right:0;z-index:99999;font:12px monospace;padding:6px 10px;color:#fff;" +
      "background:" + (failed.length ? "#b91c1c" : "#15803d");
    b.textContent = (failed.length ? "✕ web coord tests FAILED " : "✓ web coord tests passed ") +
      `(${results.length - failed.length}/${results.length})` +
      (failed.length ? " — " + failed.slice(0, 3).map((f) => f.name).join("; ") : "");
    (document.body || document.documentElement).appendChild(b);
  } catch (_) { /* headless / no DOM — console + global are enough */ }
})();
