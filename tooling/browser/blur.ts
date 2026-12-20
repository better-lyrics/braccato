// A shrinking glow used to move every blurred line below it in the atlas.
// Count the regions in both passes and check the cached pixels after a seek.
import { runReport } from "./harness";

runReport(`
    const view = new Renderer(mount);
    view.setFonts([window.fixtureFont]);
    const proto = GPURenderPassEncoder.prototype;
    const {setPipeline, draw} = proto;
    const pipelines = new WeakMap();
    const regions = [];
    proto.setPipeline = function(pipeline) {
      pipelines.set(this, pipeline.label);
      return setPipeline.call(this, pipeline);
    };
    proto.draw = function(...args) {
      if (pipelines.get(this) === "blur") regions.push(args[1]);
      return draw.apply(this, args);
    };
    const sample = async time => {
      view.setTime(time, false);
      await wait();
      return pixels(view);
    };
    try {
      view.setTheme(".blyrics-container { --blyrics-line-blur: 0 1.125px 2px 4px 8px; " +
        "--blyrics-glow-color: red; --blyrics-highlight-glow-radius-from: 22px; " +
        "--blyrics-font-size: 40px; --blyrics-lyric-inactive-color: white; }");
      view.setLyrics(["Glowing", "Static", "Still words", "Anticipation", "A longer line"].map((words, i) => {
        const part = { words, startTimeMs: i * 7000, durationMs: 5000 };
        return { ...part, parts: [part] };
      }), {});
      view.setTime(.1, false);
      for (let i = 0; i < 120 && !view.stats().drawnFrames; i++) await wait();
      const first = await sample(.2);
      const initial = Math.max(...regions);
      regions.length = 0;
      const changed = await sample(1.5);
      const repeat = await sample(.2);
      return {
        "both the glow and distant lines start blurred": initial > 1,
        "only the glow needs the two blur passes after each seek":
          regions.length === 4 && regions.every(n => n === 1),
        "changing the glow and seeking back restores the same pixels":
          first.some((v,i) => v !== changed[i]) && first.every((v,i) => v === repeat[i]),
      };
    } finally {
      proto.setPipeline = setPipeline;
      proto.draw = draw;
      view.destroy();
      view.free();
    }
`);
