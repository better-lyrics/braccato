// Compare the default native module with the same module after a glyph shader failure.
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
    const results = { "rejected the glyph shader": false };
    const create = gpu => {
      if (gpu) return new native.Renderer(mount);
      // The glyph vertex shader fetches records by instance ID. The other
      // programs read vertex attributes and must still link successfully.
      const proto = WebGL2RenderingContext.prototype;
      const getParameter = proto.getShaderParameter;
      proto.getShaderParameter = function(shader, name) {
        if (name === this.COMPILE_STATUS && this.getShaderSource(shader).includes("gl_InstanceID")) {
          results["rejected the glyph shader"] = true;
          return false;
        }
        return getParameter.call(this, shader, name);
      };
      try { return new native.Renderer(mount); }
      finally { proto.getShaderParameter = getParameter; }
    };
    const render = async gpu => {
      const view = create(gpu);
      view.setFonts(fonts);
      const frames = [];
      for (const stages of ["9", "exact"]) {
        view.setTheme(".blyrics-container { --blyrics-font-size: 48px; --blyrics-font-weight: 450; " +
          "--blyrics-word-pulse-weight: 400; --blyrics-word-pulse-scope: letter; " +
          "--blyrics-font-weight-stages: " + stages + "; }");
        const words = "Glow صباح الخير 123";
        view.setLyrics([{ words, startTimeMs:0, durationMs:5000,
          parts:[{ words, startTimeMs:0, durationMs:2000 }] }], {});
        let masks;
        for (const time of [.25, .95, .25]) {
          view.setTime(time,false);
          for (let i=0;i<10;i++) await new Promise(requestAnimationFrame);
          const copy = view.snapshot();
          frames.push(copy.getContext("2d").getImageData(0,0,copy.width,copy.height).data);
          const stats = view.stats();
          if (!stats.nativeText) throw Error("Native layout unavailable");
          if (gpu) {
            if (!stats.gpuGlyphs) throw Error("Expected GPU masks in the default native module.");
            if (masks !== undefined) {
              const key = stages + " refreshes masks only for exact weights";
              results[key] = results[key] !== false && ((stats.gpuGlyphs > masks) === (stages === "exact"));
            }
            masks = stats.gpuGlyphs;
          } else if (stats.gpuGlyphs !== 0) throw Error("Expected CPU fallback");
        }
      }
      if (gpu) {
        // Switching to browser text must restore the texture units and premultiplied blend state.
        const count = view.stats().gpuGlyphs;
        view.setFonts([]);
        view.setTime(1.25,false);
        for (let i=0;i<10;i++) await new Promise(requestAnimationFrame);
        const copy = view.snapshot();
        const pixels = copy.getContext("2d").getImageData(0,0,copy.width,copy.height).data;
        results["browser text after GPU masks"] = !view.stats().nativeText && view.stats().gpuGlyphs === count &&
          pixels.some((v,i) => i%4===3 && v>100);
        const gl = view.canvas.getContext("webgl2");
        results["WebGL state"] = gl.getError() === gl.NO_ERROR;
      }
      view.destroy();
      view.free();
      return frames;
    };
    const expected = await render(false);
    const actual = await render(true);
    for (const [i,pixels] of actual.entries()) {
      const reference = expected[i];
      let ink=0, error=0;
      for(let j=3;j<pixels.length;j+=4) {
        ink+=reference[j];
        error+=Math.abs(reference[j]-pixels[j]);
      }
      results["frame "+i+" coverage"] = ink>0 && pixels.length===reference.length && error/ink<.02;
    }
    return results;
  })()`);
  for (const [name, ok] of Object.entries(report)) check.expect(name, ok);
});
