// Compare the playback paths before, during and after a failure in the browser
// command batch. Each snapshot takes a new time and must draw in that same call.
import { runCheck } from "./harness";

runCheck(async check => {
  for (const mode of [
    "text only",
    "compact glow",
    "copied glow",
    "blur atlas",
    "exact weights",
    "weighted glow",
    "weights only",
    "line background",
    "gradient",
  ]) {
    const report = await check.evaluate<Record<string, boolean>>(`(async () => {
    const gradient = ${mode === "gradient"};
    const panel = ${mode === "line background"} || gradient;
    // Both encoders draw with the same pipelines, except for panels, once their own is compiled.
    const fromBatch = () => new Error().stack.includes("commands.js");
    const canvasLabels = panel ? ["quads onto the canvas", "quads onto the canvas: fs_panels"] : ["text onto the canvas"];
    const weightedGlow = ${mode === "weighted glow"};
    const masksOnly = ${mode === "weights only"};
    const exact = ${mode === "exact weights"} || weightedGlow || masksOnly;
    // Beside a cached line blur, small glows are copied into its atlas.
    // A sharper glow around a longer word still takes the render passes.
    const copied = ${mode === "copied glow" || mode === "exact weights"};
    const passes = ${mode === "blur atlas"};
    const atlas = copied || passes;
    const plain = ${mode === "text only"};
    const core = await import(navigator.gpu ? "/pkg/braccato_core_rs.js" : "/pkg/webgl/braccato_gl.js");
    const { memory } = await core.default();
    const { joinPresentation } = await import("/js/commands.js");
    const view = new core.Renderer(document.getElementById("mount"));
    view.setFonts([window.fixtureFont]);
    const proto = GPURenderPassEncoder.prototype;
    const original = proto.setPipeline;
    const compute = GPUComputePassEncoder.prototype;
    const dispatch = compute.setPipeline;
    const encoder = GPUCommandEncoder.prototype;
    const begin = encoder.beginRenderPass;
    const copy = encoder.copyTextureToTexture;
    let leave, grew = 0;
    let rejected = 0;
    if (plain) {
      encoder.beginRenderPass = function(descriptor) {
        if (descriptor.colorAttachments[0]?.view instanceof GPUTexture) {
          rejected++;
          throw new TypeError("requires an explicit view");
        }
        return begin.call(this, descriptor);
      };
    }
    let glow = 0, mips = 0, copies = 0;
    encoder.copyTextureToTexture = function(...args) {
      copies++;
      return copy.apply(this, args);
    };
    compute.setPipeline = function(pipeline) {
      if (/^(compact )?glow$/.test(pipeline.label) && fromBatch()) glow++;
      return dispatch.call(this, pipeline);
    };
    let batched = 0, general = 0, masks = 0, clears = 0, failNext = false, last = "";
    proto.setPipeline = function(pipeline) {
      if (pipeline.label === "glyph masks") masks++;
      if (pipeline.label.endsWith("mip levels") && fromBatch()) mips++;
      if (pipeline.label === "clear blur regions") clears++;
      if (canvasLabels.includes(pipeline.label)) {
        if (!fromBatch()) general++;
        else {
          batched++;
          last = pipeline.label;
          if (failNext) {
            failNext = false;
            throw new Error("reject this command batch");
          }
        }
      }
      return original.call(this, pipeline);
    };
    const pixels = time => {
      view.setTime(time, false);
      const copy = view.snapshot();
      return copy.getContext("2d").getImageData(0, 0, copy.width, copy.height).data;
    };
    try {
      const settings = plain || masksOnly
        ? "--blyrics-line-blur: 0; --blyrics-highlight-glow-radius-from: 0px;"
        : atlas
          ? "--blyrics-line-blur: 0 3px 4px; --blyrics-highlight-glow-radius-from: " + (passes ? "4px;" : "8px;")
          : "--blyrics-line-blur: 0; --blyrics-highlight-glow-radius-from: 16px;";
      const weight = exact
        ? "--blyrics-font-weight-stages: exact; --blyrics-word-pulse-weight: 330; --blyrics-font-weight: 450; " +
          "--blyrics-word-pulse-scope: letter; --blyrics-word-pulse-settle: 1s; " +
          "--blyrics-word-pulse-width: 0.125; --blyrics-word-pulse-attack: .3s;"
        : "";
      const background = panel
        ? "--blyrics-line-bg-color: rgba(49,65,85,.58); --blyrics-line-border-radius: 8.25px; " +
          "--blyrics-line-border-color: #ffcc77; --blyrics-line-border-width: 2.25px;"
        : "";
      const backdrop = gradient ? "--blyrics-backdrop: linear-gradient(180deg, #213344 0%, #161115 100%);" : "";
      view.setTheme(".blyrics-container { --blyrics-font-size: 40px; --blyrics-glow-color: red; " + settings + weight + background + backdrop + " }");
      view.setLyrics(Array.from({ length: atlas ? 4 : 1 }, (_, i) => {
        const part = { words: passes ? "illuminatinglight" : "Glowing", startTimeMs: i * 6700, durationMs: atlas || exact ? 1700 : 5000 };
        return { ...part, durationMs: 5000, parts: [part] };
      }), {});
      view.setTime(.1, false);
      // Software adapters can spend several seconds compiling the first pipelines.
      const deadline = performance.now() + 30000;
      while (!view.stats().drawnFrames) {
        if (performance.now() >= deadline) throw new Error("WebGPU did not draw the first frame");
        await new Promise(requestAnimationFrame);
      }
      // The shader for plain panels takes over once it is compiled.
      const settled = () => !panel || gradient || last.endsWith("fs_panels");
      for (let i = 0; i < 120 && !settled(); i++) {
        await new Promise(requestAnimationFrame);
        pixels(.1 + i / 2000);
      }
      freeze();
      passUndrawn(2000);
      pixels(.15);
      glow = mips = masks = clears = copies = batched = 0;
      if (copied || exact) {
        // The background runs after the batch enters JS and before it reads
        // the mask ranges and glow rectangles. Invalidate any earlier views.
        const canvas = document.querySelector("#mount canvas").getContext("webgpu");
        leave = joinPresentation(canvas.getConfiguration().device, () => {
          memory.grow(1);
          grew++;
        });
      }
      const expected = pixels(.35);
      // Existing command groups must upload from the new Wasm buffer.
      memory.grow(1);
      const other = pixels(.65);
      const fast = batched;
      const prepared = masks === (exact ? 2 : 0) && clears === (passes ? 2 : 0) && copies === (copied ? 2 : 0);
      const filtered = {glow, mips, masks, clears, fast, grew};
      general = 0;
      failNext = true;
      const retry = pixels(.35);
      const next = pixels(.65);
      return {
        ...(copied || exact) ? { "background memory growth preserves both batches": filtered.grew === 2 && prepared && fast === 2 } : {},
        ...weightedGlow ? { "weighted glow rebuilds mip levels before computing": filtered.glow === 2 && filtered.mips >= 2 } : {},
        ...masksOnly ? { "unblurred weights require only the glyph masks": !filtered.glow && !filtered.mips && !filtered.clears } : {},
        ...plain ? { "an older browser needs only one retry with a view": rejected === 1 } : {},
        ...panel ? { "panels get a cheaper shader unless they have gradients": last.endsWith("fs_panels") === !gradient } : {},
        "playback uses the expected batch": prepared && fast === 2 && expected.some((x,i) => x !== other[i]),
        "a rejected batch falls back for this frame and the next": !failNext && batched === fast + 1 && general === 2,
        "the fallback preserves pixels including the failed frame":
          expected.length === retry.length && other.length === next.length &&
          expected.every((x,i) => x === retry[i]) && other.every((x,i) => x === next[i]),
      };
    } finally {
      leave?.();
      thaw();
      proto.setPipeline = original;
      compute.setPipeline = dispatch;
      if (plain) encoder.beginRenderPass = begin;
      encoder.copyTextureToTexture = copy;
      view.destroy();
      view.free();
    }
  })()`);
    for (const [name, ok] of Object.entries(report)) check.expect(name, ok, `(${mode})`);
  }
});
