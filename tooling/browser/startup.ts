// BRACCATO_FORCE_WEBGL=1 pnpm exec tsx tooling/browser/startup.ts
import { runCheck } from "./harness";

const song = `[{ words: "office", startTimeMs: 0, durationMs: 5000 }]`;
const waitFor = `async (condition, ms) => {
  const end = Date.now() + ms;
  while (!condition() && Date.now() < end) await new Promise(done => setTimeout(done, 50));
  return Boolean(condition());
}`;

runCheck(async check => {
  const framed = await check.evaluate<boolean>(`(async () => {
    const core = await import("/js/renderer.js");
    const waitFor = ${waitFor};
    const frame = document.body.appendChild(document.createElement("iframe"));
    frame.style.cssText = "position:fixed;inset:0;width:600px;height:400px";
    const mount = frame.contentDocument.body.appendChild(frame.contentDocument.createElement("div"));
    const view = core.createLyricsRenderer({ document: frame.contentDocument, window: frame.contentWindow, mount });
    view.setLyrics(${song});
    view.tick(1, { isPlaying: false });
    const drew = await waitFor(() => view.renderer.stats().drawnFrames > 0, 8000);
    const tall = parseFloat(view.renderer.canvas.style.height) > 10;
    view.destroy();
    frame.remove();
    return drew && tall;
  })()`);
  check.expect("Lyrics draw in another window", framed);

  const stalled = await check.evaluate<{ early: boolean; phases: string[] }>(`(async () => {
    const core = await import("/js/renderer.js");
    const waitFor = ${waitFor};
    const mount = document.getElementById("mount");
    const context = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = function(type, ...args) {
      return type === "webgl2" ? {} : context.call(this, type, ...args);
    };
    const adapter = window.GPU?.prototype.requestAdapter;
    if (adapter) GPU.prototype.requestAdapter = () => new Promise(() => {});
    const phases = [];
    const onError = event => phases.push(event.detail.phase);
    mount.addEventListener("braccato:error", onError);
    const view = core.createLyricsRenderer({ document, window, mount });
    try {
      view.setLyrics(${song});
      view.tick(1, { isPlaying: false });
      const early = await waitFor(() => phases.length, 4000);
      await waitFor(() => phases.length, 20000);
      return { early, phases };
    } finally {
      view.destroy();
      mount.removeEventListener("braccato:error", onError);
      HTMLCanvasElement.prototype.getContext = context;
      if (adapter) GPU.prototype.requestAdapter = adapter;
    }
  })()`);
  check.expect("A slow start is given time", !stalled.early);
  check.expect("A start that never finishes reports one GPU error", stalled.phases.join() === "gpu");

  if (!(await check.evaluate<boolean>("Boolean(navigator.gpu)"))) return;
  const backends = await check.evaluate<{ stalled: string; next: string; blocked: string }>(`(async () => {
    const core = await import("/js/renderer.js");
    const waitFor = ${waitFor};
    const mount = document.getElementById("mount");
    const adapter = GPU.prototype.requestAdapter;
    const show = async block => {
      const view = core.createLyricsRenderer({ document, window, mount });
      view.setLyrics(${song});
      view.tick(1, { isPlaying: false });
      const start = realNow();
      while (realNow() - start < block);
      await waitFor(() => view.renderer.stats().drawnFrames > 0, 15000);
      const backend = view.renderer.backend;
      view.destroy();
      return backend;
    };
    try {
      GPU.prototype.requestAdapter = () => new Promise(() => {});
      const stalled = await show(0);
      GPU.prototype.requestAdapter = adapter;
      const next = await show(0);
      const blocked = await show(10500);
      return { stalled, next, blocked };
    } finally {
      GPU.prototype.requestAdapter = adapter;
    }
  })()`);
  check.expect("A stalled WebGPU start moves on to WebGL2", backends.stalled === "webgl2");
  check.expect("The next view does not wait for the stalled one", backends.next === "webgpu");
  check.expect("Time the page was blocked is not held against the start", backends.blocked === "webgpu");
});
