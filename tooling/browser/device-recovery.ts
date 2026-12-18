// Emulate a browser that cannot share its canvas between the compositor
// and the first adapter. Exercise the real recovery path on one GPU.
import { runCheck } from "./harness";

runCheck(async check => {
  const result = await check.evaluate<Record<string, boolean>>(`(async () => {
    const core = await import("/pkg/braccato_core_rs.js");
    await core.default();
    const mount = document.getElementById("mount");
    const adapter = GPU.prototype.requestAdapter;
    const device = GPUAdapter.prototype.requestDevice;
    const choices = [], devices = [], failures = [], lose = [];
    const onError = event => failures.push(event.detail.phase);
    const frame = () => new Promise(requestAnimationFrame);
    const wait = async condition => {
      for (let i = 0; i < 120 && !condition(); i++) await frame();
      if (!condition()) throw new Error("Recovery timed out waiting for " + condition);
    };
    const rejectCanvas = d => d.dispatchEvent(new GPUUncapturedErrorEvent("uncapturederror", {
      error: new GPUValidationError("Requested allocation size (3194880) is smaller than the image requires (3383296).")
    }));
    GPU.prototype.requestAdapter = function(options) {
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
    let view = new core.Renderer(mount);
    try {
      view.setTheme(".blyrics-container { --blyrics-font-size: 36px; }");
      view.setLyrics([{ words: "Paused", startTimeMs: 0, durationMs: 5000 }], {});
      view.setTime(2, false);
      await wait(() => view.stats().drawnFrames > 0);
      freeze();
      frozenAt += 2000;
      await frame();
      const pixels = () => {
        const copy = view.snapshot();
        return copy.getContext("2d").getImageData(0, 0, copy.width, copy.height).data;
      };
      devices[0].dispatchEvent(new GPUUncapturedErrorEvent("uncapturederror", {
        error: new GPUValidationError("Invalid TextureView")
      }));
      for (let i = 0; i < 5; i++) await frame();
      const unrelated = choices.length === 1 && failures.length === 0;
      const before = pixels();
      const frames = view.stats().drawnFrames;
      rejectCanvas(devices[0]);
      rejectCanvas(devices[0]);
      await wait(() => devices.length >= 2 && view.stats().drawnFrames > frames);
      const after = pixels();
      const resumed = choices.join() === "low-power,high-performance" && failures.length === 0;
      const restored = before.some(x => x > 0) && before.length === after.length && before.every((x, i) => x === after[i]);
      lose[0]("Old device reset");
      rejectCanvas(devices[0]);
      for (let i = 0; i < 5; i++) await frame();
      const stale = choices.length === 2 && failures.length === 0;
      rejectCanvas(devices[1]);
      await wait(() => failures.length);
      for (let i = 0; i < 5; i++) await frame();
      const bounded = choices.length === 2 && failures.join() === "gpu";
      view.destroy();
      view.free();
      choices.length = devices.length = failures.length = lose.length = 0;
      view = new core.Renderer(mount);
      view.setLyrics([{ words: "Again", startTimeMs: 0, durationMs: 5000 }], {});
      view.setTime(2, false);
      await wait(() => view.stats().drawnFrames > 0);
      const first = view.stats().drawnFrames;
      lose[0]("Device reset");
      await wait(() => devices.length >= 2 && view.stats().drawnFrames > first);
      const retry = choices.join() === "low-power,low-power";
      const second = view.stats().drawnFrames;
      lose[1]("vkAllocateMemory failed with <Unknown VkResult: -1000072003>");
      await wait(() => devices.length >= 3 && view.stats().drawnFrames > second);
      const switched = choices.join() === "low-power,low-power,high-performance" && !failures.length && view.stats().drawnFrames > second;
      return { unrelated, resumed, restored, stale, bounded, retry, switched };
    } finally {
      view.destroy();
      view.free();
      mount.removeEventListener("braccato:error", onError);
      GPU.prototype.requestAdapter = adapter;
      GPUAdapter.prototype.requestDevice = device;
    }
  })()`);
  check.expect("Unrelated validation errors leave the device alone", result.unrelated);
  check.expect("Ordinary device loss preserves the low-power preference", result.retry);
  check.expect("Vulkan import loss also recovers with the other preference", result.switched);
  check.expect("Repeated canvas import errors select the other adapter preference once", result.resumed);
  check.expect("Paused lyrics are redrawn on the replacement device", result.restored);
  check.expect("A stale device cannot interrupt the new one", result.stale);
  check.expect("Two incompatible adapter preferences report one GPU error", result.bounded);
});
