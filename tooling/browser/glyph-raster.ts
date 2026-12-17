// BRACCATO_TEST_FONTS=Variable.woff2:Arabic.woff2 pnpm exec tsx tooling/browser/glyph-raster.ts
import { readFileSync } from "node:fs";
import { delimiter } from "node:path";
import { runCheck } from "./harness";

const files = process.env.BRACCATO_TEST_FONTS?.split(delimiter) ?? [];
if (files.length < 2) throw new Error("Set BRACCATO_TEST_FONTS to variable Latin and Arabic WOFF2 paths");
const fonts = files.map(file => readFileSync(file).toString("base64"));

runCheck(async check => {
  const report = await check.evaluate<Record<string, boolean>>(`(async () => {
    const native = await import("/pkg/native/braccato_core_rs.js");
    await native.default();
    const fonts = ${JSON.stringify(fonts)}.map(s => native.decodeWebFont(Uint8Array.from(atob(s), c => c.charCodeAt(0))));
    const mount = document.getElementById("mount");
    const results = {};
    const view = new native.Renderer(mount);
    const submit = GPUQueue.prototype.submit;
    let submits = 0;
    GPUQueue.prototype.submit = function(commands) {
      submits++;
      return submit.call(this, commands);
    };
    const pixels = () => {
      const copy = view.snapshot();
      return copy.getContext("2d").getImageData(0,0,copy.width,copy.height).data;
    };
    const wait = async n => { for (let i=0;i<n;i++) await new Promise(requestAnimationFrame); };
    try {
      view.setFonts(fonts);
      for (const stages of ["9", "exact"]) {
        view.setTheme(".blyrics-container { --blyrics-font-size: 48px; --blyrics-font-weight: 450; " +
          "--blyrics-word-pulse-weight: 400; --blyrics-word-pulse-scope: letter; " +
          "--blyrics-font-weight-stages: " + stages + "; }");
        view.setLyrics(["Glow صباح الخير 123","Under the moon","Hello again"].map(words => ({
          words, startTimeMs:0, durationMs:5000, parts:[{ words, startTimeMs:0, durationMs:2000 }]
        })), {});
        for (let i=0;i<120 && !view.stats().drawnFrames;i++) await wait(1);
        const stats = view.stats();
        if (!stats.nativeText || stats.backend !== "webgpu") throw Error("Expected native text and WebGPU");
        const timed = view.setProfiling(true);
        let masks, first;
        for (const time of [.25, .95, .25]) {
          const before = view.stats().drawnFrames;
          submits = 0;
          view.setTime(time,false);
          await wait(10);
          const data = pixels();
          const stats = view.stats();
          if (!stats.gpuGlyphs) throw Error("Expected GPU masks in the default native module.");
          if (masks !== undefined) {
            const key = stages + " refreshes masks only for exact weights";
            results[key] = results[key] !== false && ((stats.gpuGlyphs > masks) === (stages === "exact"));
            const batch = stages + " one submission per draw";
            results[batch] = results[batch] !== false && submits === stats.drawnFrames - before && submits > 0;
          }
          masks = stats.gpuGlyphs;
          if (!first) first = data;
          else if (time === .25) {
            let ink = 0, error = 0;
            for (let j=3;j<data.length;j+=4) {
              ink += first[j];
              error += Math.abs(first[j]-data[j]);
            }
            results[stages+" seek restores coverage"] = ink>0 && data.length===first.length && error/ink<.02;
          }
        }
        if (timed) results[stages+" GPU timer"] = view.takeProfile().gpu.some(ms => ms>0);
      }
      const count = view.stats().gpuGlyphs;
      view.setFonts([]);
      view.setTime(1.25,false);
      await wait(10);
      const data = pixels();
      results["browser text after GPU masks"] = !view.stats().nativeText && view.stats().gpuGlyphs === count &&
        data.some((v,i) => i%4===3 && v>100);
    } finally {
      GPUQueue.prototype.submit = submit;
      view.destroy();
      view.free();
    }
    return results;
  })()`);
  for (const [name, ok] of Object.entries(report)) check.expect(name, ok);
});
