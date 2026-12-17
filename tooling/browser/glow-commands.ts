// Compare one overlaid word before, during and after a failure in the browser
// command batch. Each snapshot takes a new time and must draw in that same call.
import { runCheck } from "./harness";

runCheck(async check => {
  const report = await check.evaluate<Record<string, boolean>>(`(async () => {
    const core = await import("/pkg/braccato_core_rs.js");
    const view = new core.Renderer(document.getElementById("mount"));
    const proto = GPURenderPassEncoder.prototype;
    const original = proto.setPipeline;
    let batched = 0, general = 0, failNext = false;
    proto.setPipeline = function(pipeline) {
      if (pipeline.label === "batched text") {
        batched++;
        if (failNext) {
          failNext = false;
          throw new Error("reject this command batch");
        }
      }
      if (pipeline.label === "text onto the canvas") general++;
      return original.call(this, pipeline);
    };
    const pixels = time => {
      view.setTime(time, false);
      const copy = view.snapshot();
      return copy.getContext("2d").getImageData(0, 0, copy.width, copy.height).data;
    };
    try {
      view.setTheme(".blyrics-container { --blyrics-line-blur: 0; --blyrics-font-size: 40px; " +
        "--blyrics-glow-color: red; --blyrics-highlight-glow-radius-from: 16px; }");
      const part = { words: "Glowing", startTimeMs: 0, durationMs: 5000 };
      view.setLyrics([{ ...part, parts: [part] }], {});
      view.setTime(.1, false);
      for (let i = 0; i < 120 && !view.stats().drawnFrames; i++) await new Promise(requestAnimationFrame);
      freeze();
      passUndrawn(2000);
      pixels(.15);
      batched = 0;
      const expected = pixels(.35);
      const other = pixels(.65);
      const fast = batched;
      general = 0;
      failNext = true;
      const retry = pixels(.35);
      const next = pixels(.65);
      return {
        "changing the glow uses one batch per frame": fast === 2 && expected.some((x,i) => x !== other[i]),
        "a rejected batch falls back for this frame and the next": !failNext && batched === fast + 1 && general === 2,
        "the fallback preserves pixels including the failed frame":
          expected.every((x,i) => x === retry[i]) && other.every((x,i) => x === next[i]),
      };
    } finally {
      thaw();
      proto.setPipeline = original;
      view.destroy();
      view.free();
    }
  })()`);
  for (const [name, ok] of Object.entries(report)) check.expect(name, ok);
});
