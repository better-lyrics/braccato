// Letters a theme turns or skews are drawn the same by the command batch and by the regular
// encoder, on the canvas and in the blur atlas. Other themes keep the plain vertex stage.
import { runReport } from "./harness";

runReport(`
    const proto = GPURenderPassEncoder.prototype;
    const setPipeline = proto.setPipeline;
    const create = GPUDevice.prototype.createRenderPipeline;
    const createAsync = GPUDevice.prototype.createRenderPipelineAsync;
    const stages = new WeakMap(), used = new Set();
    GPUDevice.prototype.createRenderPipeline = function(descriptor) {
      const pipeline = create.call(this, descriptor);
      stages.set(pipeline, descriptor.vertex.entryPoint);
      return pipeline;
    };
    GPUDevice.prototype.createRenderPipelineAsync = async function(descriptor) {
      const pipeline = await createAsync.call(this, descriptor);
      stages.set(pipeline, descriptor.vertex.entryPoint);
      return pipeline;
    };
    let batched = 0, composed = 0, reject = false;
    proto.setPipeline = function(pipeline) {
      used.add(stages.get(pipeline));
      if (pipeline.label === "quads into the atlas") composed++;
      if (new Error().stack.includes("commands.js")) {
        batched++;
        if (reject) throw new Error("reject this command batch");
      }
      return setPipeline.call(this, pipeline);
    };
    const text = "Tilted type";
    const themes = {
      plain: {},
      turned: { "--blyrics-letter-animation": "turn" },
      skewed: { "--blyrics-letter-animation": "skew" },
      glowing: {
        "--blyrics-letter-animation": "turn", "--blyrics-glow-color": "red",
        "--blyrics-highlight-glow-radius-from": "16px", "--blyrics-highlight-glow-radius-to": "16px",
      },
    };
    const still = (name, value) => [{ offset: "from, to", values: { [name]: value } }];
    const program = theme => ({ sync: "richsync", playing: false, host: { root: 16, mode: "scroll" }, rules: [{
      conditions: [],
      values: {
        "--blyrics-font-size": "48px", "--blyrics-highlight-glow-radius-from": "0px", "--blyrics-line-blur": "0",
        ...themes[theme],
      },
      keyframes: { turn: still("--paint-rotate", "30"), skew: still("--paint-skew-x", "25") },
    }] });
    // The image of one theme from the command batch, or with it rejected from the regular encoder.
    const draw = async (theme, fallback) => {
      const view = new Renderer(mount);
      view.setFonts([window.fixtureFont]);
      view.setProgram("", program("plain"));
      view.setLyrics([0, 1, 2].map(i => {
        const part = { words: text, startTimeMs: i * 4000, durationMs: 4000 };
        return { ...part, parts: [part] };
      }), {});
      view.setTime(1, false);
      for (let i = 0; i < 300 && !view.stats().drawnFrames; i++) await wait();
      // Another theme on the same device, as a host applies one.
      view.setProgram("", program(theme));
      await new Promise(done => setTimeout(done, 1200));
      batched = composed = 0;
      used.clear();
      reject = fallback;
      view.setTime(2, false);
      await wait(30);
      const image = pixels(view), counted = batched, atlas = composed > 0;
      reject = false;
      view.destroy();
      view.free();
      return { image, counted, atlas, stages: new Set(used) };
    };
    // Rounding may differ by one step between the two.
    const differ = (a, b) => a.image.length !== b.image.length || a.image.some((x, i) => Math.abs(x - b.image[i]) > 1);
    try {
      const plain = await draw("plain", false), report = {};
      report["a theme with upright letters keeps the plain stage"] = plain.counted > 0 && !plain.stages.has("vs_affine");
      for (const theme of ["turned", "skewed", "glowing"]) {
        const batch = await draw(theme, false), regular = await draw(theme, true);
        report["the command batch draws letters " + theme] = batch.counted > 0 && batch.stages.has("vs_affine") && differ(batch, plain);
        report["letters " + theme + " match the regular encoder"] = !differ(batch, regular);
        if (theme === "glowing") report["their glow goes through the blur atlas"] = batch.atlas && regular.atlas;
      }
      return report;
    } finally {
      proto.setPipeline = setPipeline;
      GPUDevice.prototype.createRenderPipeline = create;
      GPUDevice.prototype.createRenderPipelineAsync = createAsync;
    }
`);
