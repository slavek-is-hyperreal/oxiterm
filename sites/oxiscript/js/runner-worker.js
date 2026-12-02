// OxiScript playground runner: a module Web Worker. The page never runs the visitor's program itself.
// It loads the runner bundle (compiler + oxiscript-runtime/wasmi, the same code `oxi run` uses) on 'init' and
// runs one program per 'run' message with a fuel limit. The page terminates this worker on Stop or timeout.
let mod = null;

self.onmessage = async (e) => {
  const m = e.data;
  try {
    if (m.type === 'init') {
      const ns = await import(m.url);
      await ns.default();
      mod = ns;
      self.postMessage({ type: 'ready' });
    } else if (m.type === 'run' && mod) {
      const t0 = performance.now();
      const json = mod.run(m.src, m.fuel);
      self.postMessage({ type: 'result', json, ms: Math.round(performance.now() - t0) });
    } else if (m.type === 'canvasRun' && mod) {
      // host:canvas@1: main runs now; a frame callback keeps a session in this worker, stepped by 'canvasStep'.
      const t0 = performance.now();
      const json = mod.canvas_start(m.src, m.fuel, m.w, m.h);
      const pixels = mod.canvas_pixels();
      self.postMessage({ type: 'canvasResult', json, pixels, ms: Math.round(performance.now() - t0) }, [pixels.buffer]);
    } else if (m.type === 'canvasStep' && mod) {
      const json = mod.canvas_step(m.n || 1);
      const pixels = mod.canvas_pixels();
      self.postMessage({ type: 'canvasFrame', json, pixels }, [pixels.buffer]);
    } else if (m.type === 'canvasStop' && mod) {
      mod.canvas_stop();
    }
  } catch (err) {
    self.postMessage({ type: 'error', message: String(err) });
  }
};
