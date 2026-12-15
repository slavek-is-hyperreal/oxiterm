// Node verification test for the browser-side Stream Media Packet (SMP) parser/encoder and
// canvas sink wiring in `assets/index.html` (no browser, no wasm bundle required).
// Run by lead: `node oxiterm-server/tests/stream_web_node.mjs`
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const assets = join(dirname(fileURLToPath(import.meta.url)), '..', 'assets');
const html = readFileSync(join(assets, 'index.html'), 'utf8');
let code = html.split('<script type="module">')[1].split('</script>')[0];
code = code.replace("/*__OXITERM_WEB_TEST_HOOK__*/", `
  window.__STREAM_TEST__ = {
    encodeStreamCaps,
    encodeStreamCtrlRequestKey,
    parseStreamPacket,
    onMessage,
    activeStreams,
    setTerm: (t) => { term = t; },
    setSock: (s) => { currentSocket = s; },
  };
`);
code = code.replace(/\n\s*boot\(\);\n/, '\n');
code = code.replace(/const oxi = await import\([^;]*;/, 'const oxi = { default() {}, WebTerminal: class {} };');

const el = () => new Proxy(function () {}, {
  get: (t, k) => (Object.hasOwn(t, k) ? t[k] : k === 'style' ? (t.style ??= {}) : k === 'getBoundingClientRect' ? () => ({ left: 0, top: 0 })
    : k === 'classList' ? { add() {}, remove() {}, toggle() {} } : k === 'textContent' || k === 'value' ? '' : (t[k] ?? (() => el()))),
  set: (t, k, v) => { t[k] = v; return true; },
  apply: () => el(),
});
const doc = { getElementById: () => el(), createElement: () => el(), body: el(), documentElement: el(),
  addEventListener() {}, removeEventListener() {}, activeElement: null, title: '' };
const win = { innerWidth: 1024, innerHeight: 800, devicePixelRatio: 1, location: { search: '?gui=1' }, addEventListener() {},
  scrollTo() {}, history: { replaceState() {} }, visualViewport: null };
globalThis.WebSocket = { OPEN: 1 };

const bitmapCalls = [];
globalThis.createImageBitmap = async (blob) => {
  bitmapCalls.push(blob.size);
  return { width: 320, height: 180, close() { this.closed = true; } };
};

const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
const fn = new AsyncFunction('document', 'window', 'matchMedia', 'ResizeObserver', 'localStorage', 'fetch', code);
await fn(doc, win, () => ({ addEventListener() {} }), class { observe() {} }, { getItem() {}, setItem() {} },
  async () => ({ ok: false }));

const api = win.__STREAM_TEST__;
if (!api) { console.error('__STREAM_TEST__ missing'); process.exit(1); }

function assert(cond, msg) {
  if (!cond) { console.error('FAIL:', msg); process.exit(1); }
}

// 1. STREAM_CAPS layout matches oxiterm-proto (`0x40`, max_streams=8, 1 entry: video, image/jpeg).
const caps = api.encodeStreamCaps();
assert(caps[0] === 0x40, 'caps opcode must be 0x40');
assert(new DataView(caps.buffer).getUint16(1, true) === 8, 'max_streams must be 8');
assert(caps[3] === 1, '1 entry');

// 2. STREAM_OPEN -> STREAM_DATA -> STREAM_CTRL(UpdateRect) -> STREAM_CLOSE drives WebTerminal canvas methods.
const calls = [];
const sent = [];
api.setSock({ readyState: 1, send: (b) => sent.push(new Uint8Array(b)) });
api.setTerm({
  open_stream: (...a) => calls.push(['open', ...a]),
  set_stream_clip: (...a) => calls.push(['clip', ...a]),
  update_stream_rect: (...a) => calls.push(['rect', ...a]),
  set_stream_frame: (...a) => calls.push(['frame', a[0], a[1].width, a[1].height]),
  repaint_streams: () => calls.push(['repaint']),
  close_stream: (id) => calls.push(['close', id]),
});

// Build 0x41 STREAM_OPEN packet
function makeOpen(id, target, x, y, w, h) {
  const kind = new TextEncoder().encode('video');
  const codec = new TextEncoder().encode('image/jpeg');
  const buf = new Uint8Array(1 + 4 + 1 + kind.length + 1 + codec.length + 4 + 16 + 2);
  const dv = new DataView(buf.buffer);
  let o = 0;
  buf[o++] = 0x41;
  dv.setUint32(o, id, true); o += 4;
  buf[o++] = kind.length; buf.set(kind, o); o += kind.length;
  buf[o++] = codec.length; buf.set(codec, o); o += codec.length;
  dv.setUint32(o, target, true); o += 4;
  dv.setFloat32(o, x, true); dv.setFloat32(o + 4, y, true); dv.setFloat32(o + 8, w, true); dv.setFloat32(o + 12, h, true); o += 16;
  buf[o++] = 0x06; // DROPPABLE | ORDERED
  buf[o++] = 0;    // 0 TLVs
  return buf;
}
function makeData(id, seq, payload) {
  const buf = new Uint8Array(22 + payload.length);
  const dv = new DataView(buf.buffer);
  buf[0] = 0x42;
  dv.setUint32(1, id, true);
  dv.setUint32(5, seq, true);
  buf[17] = 0x0b; // KEY | END_OF_UNIT | DROPPABLE
  dv.setUint32(18, payload.length, true);
  buf.set(payload, 22);
  return buf;
}
function makeClose(id) {
  const buf = new Uint8Array(7);
  buf[0] = 0x44;
  new DataView(buf.buffer).setUint32(1, id, true);
  return buf;
}

api.onMessage({ data: makeOpen(7, 42, 2.5, 3.0, 40.0, 18.0).buffer });
assert(calls.some((c) => c[0] === 'open' && c[1] === 7 && c[2] === 42), 'open_stream must be called');

// First frame (seq 1)
api.onMessage({ data: makeData(7, 1, new Uint8Array([0xff, 0xd8, 0xff, 0xd9])).buffer });
// Gap frame (seq 3) must send RequestKey (0x43 op=2)
api.onMessage({ data: makeData(7, 3, new Uint8Array([0xff, 0xd8, 0x00, 0xff, 0xd9])).buffer });
await new Promise((r) => setTimeout(r, 20));
assert(sent.some((m) => m[0] === 0x43 && m[5] === 2), 'seq gap must emit STREAM_CTRL RequestKey');
// Re-sent cached keyframe with the same seq (3) must NOT re-trigger RequestKey (no feedback loop).
const sentBeforeDup = sent.length;
api.onMessage({ data: makeData(7, 3, new Uint8Array([0xff, 0xd8, 0x00, 0xff, 0xd9])).buffer });
assert(sent.length === sentBeforeDup, 'duplicate/re-sent keyframe seq must not loop RequestKey');
assert(calls.some((c) => c[0] === 'frame' && c[1] === 7), 'set_stream_frame must be called');
assert(calls.some((c) => c[0] === 'repaint'), 'repaint_streams must be called');

// 0x43 STREAM_CTRL UpdateRect updates node rectangle and clip
function makeUpdateRect(id, x, y, w, h) {
  const buf = new Uint8Array(7 + 3 + 16);
  const dv = new DataView(buf.buffer);
  buf[0] = 0x43;
  dv.setUint32(1, id, true);
  buf[5] = 8; // UpdateRect
  buf[6] = 1; // 1 TLV
  buf[7] = 8; // RECT tag
  dv.setUint16(8, 16, true);
  dv.setFloat32(10, x, true); dv.setFloat32(14, y, true); dv.setFloat32(18, w, true); dv.setFloat32(22, h, true);
  return buf;
}
api.onMessage({ data: makeUpdateRect(7, 5.25, 4.5, 30.0, 12.0).buffer });
assert(calls.some((c) => c[0] === 'rect' && c[1] === 7 && c[2] === 5.25 && c[3] === 4.5), 'update_stream_rect must be called');

// Bad packet returns null safely
assert(api.parseStreamPacket(new Uint8Array([0x42, 1, 0, 0, 0])) === null, 'truncated packet rejected');

api.onMessage({ data: makeClose(7).buffer });
assert(calls.some((c) => c[0] === 'close' && c[1] === 7), 'close_stream must be called');
assert(api.activeStreams.size === 0, 'stream removed on close');

// 3. BAD ACTOR (BA-US1-01 / BA-US1-02): JS parser rejects huge rects, NaN clip TLV, bad TLV lengths,
// unknown flags/ops/reasons, invalid UTF-8, and >32 TLVs.
{
  // Huge rect (> 1e5) in 0x41
  assert(api.parseStreamPacket(makeOpen(1, 1, 1e38, 0, 10, 10)) === null, 'huge rect must be rejected');
  // NaN in 0x43 UpdateRect TLV
  assert(api.parseStreamPacket(makeUpdateRect(1, NaN, 0, 10, 10)) === null, 'NaN UpdateRect TLV must be rejected');
  // Invalid TLV length for RECT (len=15 instead of 16)
  const badLen = new Uint8Array(7 + 3 + 15);
  badLen[0] = 0x43; new DataView(badLen.buffer).setUint32(1, 1, true); badLen[5] = 8; badLen[6] = 1;
  badLen[7] = 8; new DataView(badLen.buffer).setUint16(8, 15, true);
  assert(api.parseStreamPacket(badLen) === null, 'wrong TLV len for RECT must be rejected');
  // Unknown ctrlOp (99)
  assert(api.parseStreamPacket(new Uint8Array([0x43, 1, 0, 0, 0, 99, 0])) === null, 'unknown ctrlOp rejected');
  // Unknown close reason (99) and invalid UTF-8 in 0x44
  assert(api.parseStreamPacket(new Uint8Array([0x44, 1, 0, 0, 0, 99, 0])) === null, 'unknown close reason rejected');
  assert(api.parseStreamPacket(new Uint8Array([0x44, 1, 0, 0, 0, 0, 2, 0xff, 0xfe])) === null, 'invalid UTF-8 rejected');
  // 0x42 with neither FRAGMENT nor END_OF_UNIT (flags=0)
  const badFlags = makeData(1, 1, new Uint8Array([1, 2]));
  badFlags[17] = 0x00;
  assert(api.parseStreamPacket(badFlags) === null, '0x42 flags=0 rejected');
  // 0x42 empty FRAGMENT
  const emptyFrag = makeData(1, 1, new Uint8Array([]));
  emptyFrag[17] = 0x04;
  assert(api.parseStreamPacket(emptyFrag) === null, '0x42 empty FRAGMENT rejected');
}

// 4. BAD ACTOR (BA-US1-13): Fast stream switching & 0xFF takeover close every ImageBitmap (0 GPU leaks)
// and activeStreams is capped at 8.
{
  const created = [];
  const held = new Map();
  let clearCount = 0;
  globalThis.createImageBitmap = async () => {
    const bmp = { width: 64, height: 64, closed: false, close() { this.closed = true; } };
    created.push(bmp);
    // Simulate async decode latency so fast close/switch races with decode completion.
    await new Promise((r) => setTimeout(r, 5));
    return bmp;
  };
  api.setTerm({
    open_stream(id) { const old = held.get(id); if (old) old.close(); held.delete(id); },
    set_stream_clip() {},
    update_stream_rect() {},
    set_stream_frame(id, bmp) { const old = held.get(id); if (old) old.close(); held.set(id, bmp); },
    repaint_streams() {},
    close_stream(id) { const old = held.get(id); if (old) old.close(); held.delete(id); },
    clear_streams() { clearCount++; for (const b of held.values()) b.close(); held.clear(); },
  });
  // Rapidly open -> send frame -> close 12 streams while decodes are in flight.
  for (let id = 100; id < 112; id++) {
    api.onMessage({ data: makeOpen(id, id, 0, 0, 10, 5).buffer });
    api.onMessage({ data: makeData(id, 1, new Uint8Array([0xff, 0xd8, 0xff, 0xd9])).buffer });
    api.onMessage({ data: makeClose(id).buffer });
  }
  await new Promise((r) => setTimeout(r, 30));
  assert(created.every((b) => b.closed), 'every in-flight ImageBitmap must be closed after rapid close');

  // Open 12 streams without closing: activeStreams capped at 8.
  for (let id = 200; id < 212; id++) {
    api.onMessage({ data: makeOpen(id, id, 0, 0, 10, 5).buffer });
  }
  assert(api.activeStreams.size === 8, `activeStreams must be capped at 8, got ${api.activeStreams.size}`);
  // 0xFF takeover clears all streams and closes held bitmaps.
  api.onMessage({ data: makeData(200, 1, new Uint8Array([0xff, 0xd8, 0xff, 0xd9])).buffer });
  await new Promise((r) => setTimeout(r, 15));
  api.onMessage({ data: new Uint8Array([0xff, 0]).buffer });
  assert(api.activeStreams.size === 0, '0xFF takeover must clear activeStreams');
  assert(clearCount > 0 && created.every((b) => b.closed), '0xFF takeover must close all ImageBitmaps');
}

// 5. BAD ACTOR (BA-US1-14): Old WASM bundle without open_stream ignores 0x41/0x42 (no decode work).
{
  let decodeAttempts = 0;
  globalThis.createImageBitmap = async () => { decodeAttempts++; return { width: 1, height: 1, close() {} }; };
  api.setSock({ readyState: 1, send() {} });
  api.setTerm({ draw_commands() {} }); // old bundle: no open_stream!
  api.onMessage({ data: makeOpen(300, 1, 0, 0, 10, 5).buffer });
  api.onMessage({ data: makeData(300, 1, new Uint8Array([0xff, 0xd8, 0xff, 0xd9])).buffer });
  await new Promise((r) => setTimeout(r, 15));
  assert(api.activeStreams.size === 0, 'old bundle without open_stream must not register streams');
  assert(decodeAttempts === 0, 'old bundle without open_stream must not decode stream frames');
}

console.log('stream_web_node: ok');
