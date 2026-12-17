// Run against either WebGPU module. Supply an outline Latin TTF for the native path.
// Compare medians on the same machine. Refresh rate affects time to the first draw.
import { readFileSync } from "node:fs";
import { runCheck } from "./harness";

const font = process.env.BRACCATO_TEST_FONT;
const encoded = font ? readFileSync(font).toString("base64") : "";

runCheck(async check => {
  const result = await check.evaluate<{ native: boolean; nodes: number; samples: unknown[] }>(`(async () => {
    const { Renderer } = await import("/pkg/braccato_core_rs.js");
    const mount = document.getElementById("mount");
    const renderer = new Renderer(mount);
    const bytes = "${encoded}";
    if (bytes) renderer.setFonts([Uint8Array.from(atob(bytes), c => c.charCodeAt(0))]);
    const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
    const measure = async action => {
      renderer.stats();
      const start = performance.now();
      action();
      const syncMs = performance.now() - start;
      let firstDrawMs, peakCpuMs = 0;
      for (let i = 0; i < 18; i++) {
        await frame();
        const stats = renderer.stats();
        peakCpuMs = Math.max(peakCpuMs, stats.maxCpuMs);
        if (stats.quads && firstDrawMs === undefined) firstDrawMs = performance.now() - start;
      }
      const copy = renderer.snapshot();
      const pixels = copy.getContext("2d").getImageData(0, 0, copy.width, copy.height).data;
      if (!firstDrawMs || !pixels.some((v,i) => i % 4 === 3 && v > 16)) throw Error("No visible draw");
      return { syncMs, firstDrawMs, peakCpuMs };
    };
    renderer.setLyrics([{ startTimeMs: 0, durationMs: 3000, words: "Warm up" }], {});
    renderer.setTime(1, false);
    for (let i = 0; i < 10; i++) await frame();
    const samples = [];
    for (let run = 0; run < 3; run++) {
      mount.style.width = "100%";
      renderer.relayout();
      for (let i = 0; i < 10; i++) await frame();
      const lyrics = Array.from({ length: 100 }, (_, i) => {
        const words = "A little light across the water in the morning " + (i + 100 * run);
        return { startTimeMs: i*3000, durationMs: 3000, words,
          parts: words.split(" ").map((s,j) => ({
            startTimeMs: i*3000 + j*300, durationMs: 300, words: s + " "
          })) };
      });
      const load = await measure(() => renderer.setLyrics(lyrics, {}));
      const resize = await measure(() => { mount.style.width = "65%"; renderer.relayout(); });
      samples.push({ load, resize });
    }
    const result = { native: !!renderer.stats().nativeText, nodes: mount.querySelectorAll("*").length, samples };
    renderer.destroy();
    renderer.free();
    return result;
  })()`);
  check.expect("requested layout active", result.native === Boolean(font));
  console.log(JSON.stringify(result, null, 2));
});
