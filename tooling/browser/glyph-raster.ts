import { runCheck } from "./harness";

runCheck(async check => {
  const report = await check.evaluate<Record<string, boolean>>(`(async () => {
    const { Renderer } = await import("/pkg/braccato_core_rs.js");
    const mount = document.getElementById("mount");
    const results = {};
    const view = new Renderer(mount);
    const writeTexture = GPUQueue.prototype.writeTexture;
    const pipeline = GPURenderPassEncoder.prototype.setPipeline;
    const areas = [];
    let uploads = 0, blurs = 0;
    GPURenderPassEncoder.prototype.setPipeline = function(next) {
      if (next.label === "blur") blurs++;
      return pipeline.call(this, next);
    };
    GPUQueue.prototype.writeTexture = function(...args) {
      uploads++;
      const size = args[3];
      areas.push(size.width * size.height);
      return writeTexture.apply(this, args);
    };
    const pixels = () => {
      const copy = view.snapshot();
      return copy.getContext("2d").getImageData(0,0,copy.width,copy.height).data;
    };
    const wait = async n => { for (let i=0;i<n;i++) await new Promise(requestAnimationFrame); };
    try {
      for (const stages of ["9", "exact"]) {
        view.setTheme(".blyrics-container { --blyrics-font-size: 48px; --blyrics-font-weight: 450; " +
          "--blyrics-word-pulse-weight: 400; --blyrics-word-pulse-scope: letter; " +
          "--blyrics-font-weight-stages: " + stages + "; }");
        view.setLyrics(["Glow صباح الخير 123","Under the moon","Hello again"].map(words => ({
          words, startTimeMs:0, durationMs:5000, parts:[{ words, startTimeMs:0, durationMs:2000 }]
        })), {});
        for (let i=0;i<120 && !view.stats().drawnFrames;i++) await wait(1);
        const stats = view.stats();
        if (stats.backend !== "webgpu") throw Error("Expected WebGPU");
        const timed = view.setProfiling(true);
        let previousUploads, first;
        for (const time of [.25, .95, .25]) {
          view.setTime(time,false);
          await wait(10);
          const data = pixels();
          if (previousUploads !== undefined) {
            const key = stages + " refreshes masks only for exact weights";
            results[key] = results[key] !== false && ((uploads > previousUploads) === (stages === "exact"));
          }
          previousUploads = uploads;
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
      areas.length = 0;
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
      const before = uploads;
      view.setTime(.35,false);
      await wait(10);
      const delta = uploads - before;
      results["only the singing line is uploaded"] = delta > 0 && delta === 1;
      results["an exact weight change uploads a smaller area than the full line"] =
        areas.at(-1) > 0 && areas.at(-1) < Math.max(...areas);
      const frame = pixels();
      const passes = blurs;
      const drawn = view.stats().drawnFrames;
      const repeat = pixels();
      results["forced redraw reuses the blurred line"] = passes > 0 && passes === blurs &&
        view.stats().drawnFrames > drawn && frame.some((v,i) => i%4===3 && v>100) &&
        frame.length === repeat.length && frame.every((v,i) => repeat[i] === v);
    } finally {
      GPURenderPassEncoder.prototype.setPipeline = pipeline;
      GPUQueue.prototype.writeTexture = writeTexture;
      view.destroy();
      view.free();
    }
    return results;
  })()`);
  for (const [name, ok] of Object.entries(report)) check.expect(name, ok);
});
