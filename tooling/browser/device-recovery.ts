// Emulate a browser that cannot share its canvas between the compositor
// and the first adapter. Exercise the real recovery path on one GPU.
import { runCheck } from "./harness";
runCheck(async check => {
  const result = await check.evaluate<Record<string, boolean>>(`(async () => {
    const core = await import("/js/renderer.js");
    const create = () => core.createLyricsRenderer({ document, window, mount });
    const mount = document.getElementById("mount");
    let flashed = false;
    const observer = new MutationObserver(records => {
      flashed ||= records.some(record => record.oldValue !== null || record.target.hasAttribute("data-waiting-for-fonts"));
    });
    const adapter = GPU.prototype.requestAdapter;
    const device = GPUAdapter.prototype.requestDevice;
    const choices = [], devices = [], failures = [], lose = [];
    const context = HTMLCanvasElement.prototype.getContext;
    const backends = [];
    const onBackend = event => backends.push(event.detail.backend === view.renderer.backend ? view.renderer.backend : "wrong");
    mount.addEventListener("braccato:backend", onBackend);
    const onError = event => failures.push(event.detail.phase);
    const frame = () => new Promise(requestAnimationFrame);
    const wait = async condition => {
      for (let i = 0; i < 600 && !condition(); i++) await frame();
      if (!condition()) throw new Error("Recovery timed out waiting for " + condition);
    };
    const rejectCanvas = d => d.dispatchEvent(new GPUUncapturedErrorEvent("uncapturederror", {
      error: new GPUValidationError("Requested allocation size (3194880) is smaller than the image requires (3383296).")
    }));
    let release;
    const startup = new Promise(resolve => { release = resolve; });
    GPU.prototype.requestAdapter = async function(options) {
      await startup;
      choices.push(options.powerPreference);
      return adapter.call(this, { ...options, powerPreference: "low-power" });
    };
    GPUAdapter.prototype.requestDevice = async function(options) {
      const d = await device.call(this, options);
      const lost = new Promise(resolve => lose.push(message => resolve({ reason: "unknown", message })));
      Object.defineProperty(d, "lost", { value: lost });
      devices.push(d);
      return d;
    };
    mount.addEventListener("braccato:error", onError);
    await core.load(undefined, {
      fonts: [],
      themeFonts: { fontOrigins: ["https://fonts.example.invalid"] },
      readThemeFont: () => new Promise(() => {}),
      subsets: () => ["delayed"],
      readSubset: async () => {
        await new Promise(resolve => setTimeout(resolve, 250));
        return window.fixtureFont;
      }
    });
    let view = create();
    try {
      view.setTheme('@font-face { font-family: Late; src: url("https://fonts.example.invalid/late.woff2"); }' +
        '.blyrics-container { --blyrics-font-size: 36px; --blyrics-font-family: "Late", sans-serif; }');
      view.setLyrics([{ words: "Paused", startTimeMs: 0, durationMs: 5000 }], { songKey: "first" });
      view.tick(2, { isPlaying: false });
      await wait(() => view.renderer.fontCount > 0);
      const line = mount.querySelector(".blyrics--line");
      const readable = line.textContent === "Paused" && line.offsetHeight > 10 && getComputedStyle(line).opacity !== "0";
      view.setLyrics([{ words: "Upgraded", startTimeMs: 0, durationMs: 5000 }], { songKey: "first" });
      await new Promise(resolve => setTimeout(resolve, 300));
      const upgraded = mount.querySelector(".blyrics--line");
      const stillReadable = upgraded.textContent === "Upgraded" && getComputedStyle(upgraded).opacity !== "0";
      release();
      await wait(() => view.renderer.stats().drawnFrames > 0);
      const replaced = !view.container.hasAttribute("data-waiting-for-fonts");
      observer.observe(mount, { attributes: true, attributeFilter: ["data-waiting-for-fonts"], attributeOldValue: true, subtree: true });
      freeze();
      frozenAt += 2000;
      await frame();
      const pixels = () => {
        const copy = view.renderer.snapshot();
        return copy.getContext("2d").getImageData(0, 0, copy.width, copy.height).data;
      };
      devices[0].dispatchEvent(new GPUUncapturedErrorEvent("uncapturederror", {
        error: new GPUValidationError("Invalid TextureView")
      }));
      for (let i = 0; i < 5; i++) await frame();
      const unrelated = choices.length === 1 && failures.length === 0;
      const before = pixels();
      const frames = view.renderer.stats().drawnFrames;
      rejectCanvas(devices[0]);
      rejectCanvas(devices[0]);
      await wait(() => devices.length >= 2 && view.renderer.stats().drawnFrames > frames);
      const after = pixels();
      const resumed = choices.join() === "low-power,high-performance" && failures.length === 0;
      const restored = before.some(x => x > 0) && before.length === after.length && before.every((x, i) => x === after[i]);
      lose[0]("Old device reset");
      rejectCanvas(devices[0]);
      for (let i = 0; i < 5; i++) await frame();
      const stale = choices.length === 2 && failures.length === 0;
      const lazy = !performance.getEntriesByType("resource").some(entry => entry.name.includes("braccato_gl"));
      const original = view.renderer.canvas;
      rejectCanvas(devices[1]);
      await wait(() => view.renderer.backend === "webgl2" && pixels().some(x => x > 0));
      for (let i = 0; i < 5; i++) await frame();
      const bounded = original !== view.renderer.canvas && choices.length === 2 && !failures.length && backends.join() === "webgpu,webgpu,webgl2";
      view.destroy();
      choices.length = devices.length = failures.length = lose.length = 0;
      view = create();
      view.setLyrics([{ words: "Again", startTimeMs: 0, durationMs: 5000 }], {});
      view.tick(2, { isPlaying: false });
      await wait(() => view.renderer.stats().drawnFrames > 0);
      const first = view.renderer.stats().drawnFrames;
      lose[0]("Device reset");
      await wait(() => devices.length >= 2 && view.renderer.stats().drawnFrames > first);
      const retry = choices.join() === "low-power,low-power";
      const second = view.renderer.stats().drawnFrames;
      lose[1]("vkAllocateMemory failed with <Unknown VkResult: -1000072003>");
      await wait(() => devices.length >= 3 && view.renderer.stats().drawnFrames > second);
      const switched = choices.join() === "low-power,low-power,high-performance" && !failures.length && view.renderer.stats().drawnFrames > second;
      GPU.prototype.requestAdapter = async () => null;
      lose[2]("No adapter left");
      await wait(() => view.renderer.backend === "webgl2" && pixels().some(x => x > 0));
      const recovered = !failures.length && backends.at(-1) === "webgl2";
      view.destroy();
      HTMLCanvasElement.prototype.getContext = function(type, ...args) {
        return type === "webgl2" ? null : context.call(this, type, ...args);
      };
      view = create();
      view.setLyrics([{ words: "Unavailable", startTimeMs: 0, durationMs: 5000 }], {});
      await wait(() => failures.length);
      for (let i = 0; i < 5; i++) await frame();
      const terminal = failures.join() === "gpu" && view.renderer.backend === null;
      return { readable, stillReadable, replaced, flashed, lazy, unrelated, resumed, restored, stale, bounded, retry, switched, recovered, terminal };
    } finally {
      observer.disconnect();
      view.destroy();
      HTMLCanvasElement.prototype.getContext = context;
      mount.removeEventListener("braccato:backend", onBackend);
      mount.removeEventListener("braccato:error", onError);
      GPU.prototype.requestAdapter = adapter;
      GPUAdapter.prototype.requestDevice = device;
    }
  })()`);
  check.expect(
    "Late fonts leave the transcript readable until the first device draws",
    result.readable && result.replaced
  );
  check.expect("A provider upgrade remains readable while both the GPU and theme font load", result.stillReadable);
  check.expect("Recovery keeps the transcript visually hidden", !result.flashed);
  check.expect("WebGPU needs no fallback assets", result.lazy);
  check.expect("Unrelated validation errors leave the device alone", result.unrelated);
  check.expect("Ordinary device loss preserves the low-power preference", result.retry);
  check.expect("Vulkan import loss also recovers with the other preference", result.switched);
  check.expect("Repeated canvas import errors select the other adapter preference once", result.resumed);
  check.expect("Paused lyrics are redrawn on the replacement device", result.restored);
  check.expect("A stale device cannot interrupt the new one", result.stale);
  check.expect("Two incompatible adapter preferences switch to WebGL2", result.bounded);
  check.expect("A failed recovery redraws paused lyrics with WebGL2", result.recovered);
  check.expect("Only failure of both backends reports one GPU error", result.terminal);
});
