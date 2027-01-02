import { runReport } from "./harness";

runReport(`
    const results = {};
    const view = new Renderer(mount);
    view.setFonts([window.fixtureFont]);

    const pipeline = GPURenderPassEncoder.prototype.setPipeline;
    let blurs = 0;
    GPURenderPassEncoder.prototype.setPipeline = function(next) {
      if (next.label === "blur") blurs++;
      return pipeline.call(this, next);
    };
    try {
      for (const stages of ["9", "exact"]) {
        view.setTheme(".blyrics-container { --blyrics-font-size: 48px; --blyrics-font-weight: 450; " +
          "--blyrics-word-pulse-weight: 400; --blyrics-word-pulse-scope: letter; " +
          "--blyrics-font-weight-stages: " + stages + "; }");
        view.setLyrics(["Glow صباح الخير 123","Under the moon","Hello again"].map(words => ({
          words, startTimeMs:0, durationMs:5000, parts:[{ words, startTimeMs:0, durationMs:2000 }]
        })), {});
        await firstFrame(() => view);
        const stats = view.stats();
        if (stats.backend !== "webgpu") throw Error("Expected WebGPU");
        const timed = view.setProfiling(true);
        let previousUploads, first;
        for (const time of [.25, .95, .25]) {
          view.setTime(time,false);
          await wait(10);
          const data = pixels(view);
          if (previousUploads !== undefined) {
            const key = stages + " refreshes masks only for exact weights";
            results[key] = results[key] !== false && ((view.stats().gpuGlyphs > previousUploads) === (stages === "exact"));
          }
          previousUploads = view.stats().gpuGlyphs;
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
      view.setTheme(".blyrics-container { --blyrics-font-size: 42px; --blyrics-font-weight: 450; " +
        "--blyrics-word-pulse-weight: 400; --blyrics-word-pulse-scope: letter; " +
        "--blyrics-font-weight-stages: exact; --blyrics-line-blur: 0 5px; }");
      view.setLyrics([
        {words:"Glow in the moonlight", startTimeMs:0, durationMs:5000, parts:[
          {words:"Glow", startTimeMs:0, durationMs:1200},
          {words:" in the moonlight", startTimeMs:3500, durationMs:1500},
        ]},
        {words:"Still here", startTimeMs:6000, durationMs:3000},
      ], {});
      blurs = 0;
      view.setTime(.15,false);
      await wait(15);
      const before = view.stats().lineUploads;
      view.setTime(.35,false);
      await wait(10);
      const delta = view.stats().lineUploads - before;
      results["only the singing line is uploaded"] = delta === 1;
      // The first weight change can grow the cells. Revisit the same two
      // weights so the test measures a patch in the existing allocation.
      view.setTime(.15,false);
      await wait(10);
      const beforePatch = view.stats().gpuGlyphs;
      view.setTime(.35,false);
      await wait(10);
      const changed = view.stats().gpuGlyphs - beforePatch;
      results["an exact weight change redraws only the active word's glyphs"] = changed > 0 && changed <= "Glow".length;
      const frame = pixels(view);
      const passes = blurs;
      const drawn = view.stats().drawnFrames;
      const repeat = pixels(view);
      results["forced redraw reuses the blurred line"] = passes > 0 && passes === blurs &&
        view.stats().drawnFrames > drawn && frame.some((v,i) => i%4===3 && v>100) &&
        frame.length === repeat.length && frame.every((v,i) => repeat[i] === v);
      const clear = () => shortenCacheTimeout(() => view.clearOnScreen());
      const resume = () => {
        view.setLyrics([{words: "After the break", startTimeMs: 0, durationMs: 5000}], {});
        view.setTime(1, false);
      };
      clear();
      const warm = view.stats().textureBytes;
      resume();
      await wait(10);
      const warmPixels = pixels(view);
      results["a quick switch keeps the line pages"] = warm > 0 && view.stats().textureBytes === warm;
      clear();
      await wait(5);
      results["an idle clear releases the line pages"] = view.stats().textureBytes === 0;
      resume();
      await wait(10);
      const resumed = pixels(view);
      results["a cleared renderer restores the same pixels"] =
        view.stats().textureBytes > 0 && resumed.some((v,i) => i%4===3 && v>0) &&
        resumed.length === warmPixels.length && resumed.every((v,i) => warmPixels[i] === v);
    } finally {
      GPURenderPassEncoder.prototype.setPipeline = pipeline;

      view.destroy();
      view.free();
    }
    return results;
`);
