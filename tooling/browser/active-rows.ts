// Compare the live WebGPU canvases, the strip that changes and the ones that keep the
// rows above and below it, with a fresh full-size render of the same synthetic lyrics.
import { runReport } from "./harness";

runReport(`
  // Use the extension's subset loading path. Accessing the public canvas
  // to hide ink while a font loads would force single-canvas rendering.
  const { configureFonts, newView } = await import("/js/fonts.js");
  configureFonts({ fonts: [], subsets: () => ["fixture"], readSubset: async () => window.fixtureFont });
  const { renderer: view, automatic } = newView(Renderer, mount);
  const pass = GPURenderPassEncoder.prototype, pipeline = pass.setPipeline;
  const gpu = GPUCanvasContext.prototype, queue = GPUQueue.prototype;
  const acquire = gpu.getCurrentTexture, submit = queue.submit;
  const pending = new Set(), saved = new Map();
  let submits = 0, moves = 0, widest = 0;
  const base = mount.querySelector("canvas");
  gpu.getCurrentTexture = function() {
    if (this.canvas.parentElement === mount) pending.add(this.canvas);
    return acquire.call(this);
  };
  queue.submit = function(buffers) {
    submit.call(this, buffers);
    if (!pending.size) return;
    submits++;
    if (pending.size > 1 || pending.has(base)) moves++;
    widest = Math.max(widest, pending.size);
    for (const canvas of pending) {
      const copy = saved.get(canvas) ?? document.createElement("canvas");
      copy.width = canvas.width;
      copy.height = canvas.height;
      copy.getContext("2d").drawImage(canvas, 0, 0);
      saved.set(canvas, copy);
    }
    pending.clear();
  };
  const strips = () => [...mount.querySelectorAll("canvas")].filter(c => c !== base);
  const top = c => Math.round((parseFloat(c.style.paddingTop) || 0) * base.height / parseFloat(base.style.height));
  // Chrome blends everything under the changing strip again on each frame.
  const apart = () => getComputedStyle(base).contentVisibility === "hidden" &&
    strips().sort((a, b) => top(a) - top(b)).every((c, i, all) => !i || top(all[i-1]) + all[i-1].height <= top(c));
  const matches = () => {
    const whole = document.createElement("canvas");
    whole.width = base.width;
    whole.height = base.height;
    const ctx = whole.getContext("2d");
    for (const canvas of strips()) {
      const copy = saved.get(canvas);
      if (!copy) return false;
      const x = Math.round((parseFloat(canvas.style.paddingLeft) || 0) * base.width / parseFloat(base.style.width));
      ctx.drawImage(copy, x, top(canvas));
    }
    const actual = ctx.getImageData(0, 0, whole.width, whole.height).data;
    const expected = pixels(view);
    let error = 0, coverage = 0;
    for (let i = 0; i < actual.length; i += 4) {
      const a = actual[i+3], b = expected[i+3];
      coverage += b;
      error += Math.abs(a-b);
      for (let c = i; c < i+3; c++) error += Math.abs(actual[c]*a-expected[c]*b)/255;
    }
    return coverage > 0 && error < coverage * .005;
  };
  try {
    // Exercise line transitions before the first viewport scroll.
    document.getElementById("scroller").style.height = "1200px";
    view.setTheme(".blyrics-container { --blyrics-font-size: 32px; --blyrics-animate-highlight-glow: 1; " +
      "--blyrics-glow-color: orange; --blyrics-highlight-glow-radius-from: 8px; }");
    const lyrics = Array.from({length: 8}, (_, i) => {
      const part = { words: "Overlapping row " + i, startTimeMs: i * 800, durationMs: 2000 };
      return {...part, parts: [part]};
    });
    automatic.song(lyrics);
    view.setLyrics(lyrics, {});
    view.setTime(.1, false);
    for (let i = 0; i < 120 && !view.stats().drawnFrames; i++) await wait();
    freeze();
    const tick = async seconds => {
      frozenAt += 33;
      view.setTime(seconds, false);
      await wait();
    };
    for (let i=0; i<12; i++) await tick(.25 + i/30);
    const first = strips();
    const entered = widest > 1 && widest < 4 && first.length === widest && first[0].height < base.height / 2;
    submits = moves = 0;
    const start = view.stats().drawnFrames;
    for (let i=0; i<54; i++) await tick(.65 + i/30);
    const frames = view.stats().drawnFrames - start;
    // The other canvases change only when the strip follows the lyrics to another line.
    const stable = frames > 40 && moves <= 6 && first[0].isConnected;
    const batched = submits === frames;
    const alone = apart();
    // Better Lyrics clones the page before it asks for the picture that goes into the clone.
    const ghost = mount.cloneNode(true);
    const forward = strips().length > 1 && matches();
    const copy = view.snapshot();
    ghost.querySelector("canvas").replaceWith(copy);
    mount.after(ghost);
    const cloned = ghost.querySelectorAll("canvas").length > 1 && getComputedStyle(copy).contentVisibility === "visible";
    ghost.remove();
    // The reference snapshot put everything back on the base canvas. Artwork the next
    // split finds on it must stay behind the changing lyrics.
    base.style.backgroundColor = "rgb(21, 43, 65)";
    base.style.backdropFilter = "blur(4px)";
    base.style.outline = "2px solid blue";
    let rejected = false;
    pass.setPipeline = function(next) {
      if (!rejected && pending.size > 1 && new Error().stack.includes("commands.js")) {
        rejected = true;
        throw new Error("reject a batch for several canvases");
      }
      return pipeline.call(this, next);
    };
    for (let i=0; i<36; i++) await tick(2.4 - i/30);
    const painted = [...mount.querySelectorAll("canvas")].filter(c =>
      getComputedStyle(c).visibility === "visible" && getComputedStyle(c).backgroundColor === "rgb(21, 43, 65)");
    const decorated = [...mount.querySelectorAll("canvas")].filter(c =>
      getComputedStyle(c).backdropFilter !== "none" || getComputedStyle(c).outlineStyle !== "none");
    const backward = strips().length > 1 && apart() && matches();
    for (let i=0; i<12; i++) await tick(1.2 - i/30);
    const parted = strips().length > 1;
    submits = 0;
    view.setFonts([], false, false);
    const kept = parted && submits === 1 && strips().length === 0;
    return {
      "the changing lines move to one short strip": entered,
      "a themed background stays visible exactly once": painted.length === 1 && painted[0] === base,
      "only the base paints the backdrop filter and outline": decorated.length === 1 && decorated[0] === base,
      "changing words leave the other canvases alone": stable,
      "nothing lies under the changing strip": alone,
      "moving the strip takes one submission": batched,
      "a copy shows in a clone of the split view": cloned,
      "overlapping glows match a complete redraw": forward,
      "a fallback for several canvases leaves no old pixels on rewind": rejected && backward,
      "taking the fonts away leaves the whole picture": kept
    };
  } finally {
    gpu.getCurrentTexture = acquire;
    queue.submit = submit;
    pass.setPipeline = pipeline;
    automatic.stop();
    thaw();
    view.destroy();
    view.free();
  }
`);
