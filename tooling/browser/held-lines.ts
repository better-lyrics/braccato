// Keep ticking a settled line, then cross its boundaries in both directions.
import { runCheck } from "./harness";

runCheck(async check => {
  for (const words of [false, true]) {
    const report = await check.evaluate<Record<string, boolean>>(`(async () => {
    const core = await import(navigator.gpu ? "/pkg/braccato_core_rs.js" : "/pkg/webgl/braccato_gl.js");
    const view = new core.Renderer(document.getElementById("mount"));
    view.setFonts([window.fixtureFont]);
    const frame = () => new Promise(requestAnimationFrame);
    const read = performance.now;
    try {
      view.setTheme(".blyrics-container { --blyrics-font-size: 36px; --blyrics-highlight-glow-min-duration: 1s;" +
        " --blyrics-word-active-opacity: 0.5; --blyrics-lyric-highlight-fade-out-duration: 1.8s; }");
      view.setLyrics(Array.from({ length: 4 }, (_, i) => ({
        words: "Hold still " + i, startTimeMs: i * 8000, durationMs: 8000,
        parts: ${words} ? [
          { words: "Hold ", startTimeMs: i * 8000, durationMs: 1200 },
          { words: "still " + i, startTimeMs: i * 8000 + (i === 1 ? 6000 : 1200), durationMs: 700 }
        ] : undefined
      })), {});
      view.setTime(3, false);
      for (let i = 0; i < 120 && !view.stats().drawnFrames; i++) await frame();
      freeze();
      // Profiling laps must measure a nonzero interval even with the
      // animation clock stopped, independent of the browser's resolution.
      let sample = 0;
      performance.now = () => read() + ++sample * .001;
      view.setProfiling(true);
      const tick = async seconds => {
        view.takeProfile();
        frozenAt += 17;
        view.setSnapshot(seconds, true, Date.now());
        await frame();
      };
      // Whether the last tick painted anything. A view at rest may ask for no frame at all.
      const painted = () => {
        const { fields, frames } = view.takeProfile();
        return frames.length > 0 && frames[frames.length - fields.length + fields.indexOf("paint")] > 0;
      };
      for (let i = 0; i < 14; i++) await tick(4 + i * .017);
      const held = !painted();
      const draws = view.stats().drawnFrames;
      await tick(8.1);
      const entered = painted() && view.stats().drawnFrames > draws;
      await tick(8.117);
      const animating = painted();
      await tick(4.3);
      const rewound = painted();
      frozenAt += 2500;
      for (let i = 0; i < 14; i++) await tick(4.817 + i * .017);
      const heldAgain = !painted();
      view.relayout();
      await tick(5.055);
      const refreshed = painted();
      const report = { held, entered, animating, rewound, heldAgain, refreshed };
      if (!${words}) {
        view.setTheme(".blyrics-container { --blyrics-font-size: 36px; --blyrics-line-active-shadow: 1px 0 4px red;" +
          " --blyrics-line-shadow-duration: 6s; }");
        for (let i = 0; i < 20; i++) await tick(4 + i * .017);
        const shadowFading = painted();
        for (let i = 0; i < 20; i++) await tick(6.2 + i * .017);
        return { ...report, shadowFading, shadowHeld: !painted() };
      }
      for (let i = 0; i < 14; i++) await tick(1.58 + i * .017);
      const secondWord = painted();
      for (let i = 0; i < 14; i++) await tick(1.82 + i * .017);
      const trailingGlow = painted();
      for (let i = 0; i < 14; i++) await tick(3.05 + i * .017);
      const activeOpacityFading = painted();
      await tick(12.1);
      frozenAt += 2500;
      for (let i = 0; i < 20; i++) await tick(12.3 + i * .017);
      const heldInGap = !painted();
      const beforeNext = view.stats().drawnFrames;
      for (let i = 0; i < 16; i++) await tick(13.9 + i * .017);
      const resumed = painted() && view.stats().drawnFrames > beforeNext;
      await tick(12.4);
      const backIntoGap = painted();

      // Measure the new transcript without the old scrolling overlay.
      view.setProfiling(false);
      await tick(.2);
      frozenAt += 3000;
      for (let i = 0; i < 12; i++) await tick(.25 + i * .017);
      const host = document.getElementById("mount");
      const canvases = () => host.querySelectorAll("canvas").length;
      const webgl = ${process.env.BRACCATO_FORCE_WEBGL === "1"};
      const backend = view.backend === (webgl ? "webgl2" : "webgpu");
      const settled = () => webgl ? canvases() === 1 : canvases() > 1;
      const ready = settled();
      const readRect = host.getBoundingClientRect;
      let measured = 0;
      host.getBoundingClientRect = function() {
        measured = Math.max(measured, canvases());
        return readRect.call(this);
      };
      try {
        view.setTheme(".blyrics-container { --blyrics-font-size: 38px; }");
        await tick(.47);
      } finally {
        delete host.getBoundingClientRect;
      }
      const measuredWithoutOverlay = measured === 1;

      // A custom plate can extend well past the text that owns it.
      view.setTheme(".blyrics-container { --blyrics-font-size: 36px; --blyrics-line-hover-bg-color: #bc4328;" +
        " --blyrics-line-hover-plate-clip: -.4 -1.2 1.35 -1.93 1.24 2.54 -.56 2.9;" +
        " --blyrics-line-hover-duration: .25s; }");
      frozenAt += 1200;
      for (let i = 0; i < 12; i++) await tick(.2 + i * .017);
      const quietQuads = view.stats().quads;
      const plateReady = settled();
      const keptNeighbours = view.stats().residentLines === 4;
      const transcript = host.querySelector(".blyrics-container");
      const box = transcript.querySelector("[data-line-number]").getBoundingClientRect();
      transcript.dispatchEvent(new PointerEvent("pointermove", {
        pointerType: "mouse", clientX: box.left + box.width / 2, clientY: box.top + box.height / 2,
      }));
      for (let i = 0; i < 9; i++) await tick(.41 + i * .017);
      const plateInView = view.stats().quads > quietQuads && canvases() === 1;
      transcript.dispatchEvent(new PointerEvent("pointerleave", { pointerType: "mouse" }));
      for (let i = 0; i < 7; i++) await tick(.57 + i * .017);
      const exitInView = canvases() === 1;
      frozenAt += 500;
      for (let i = 0; i < 10; i++) await tick(.75 + i * .017);
      const canvasesRestored = settled();
      return {
        ...report, secondWord, trailingGlow, activeOpacityFading, heldInGap, resumed, backIntoGap,
        backend, ready, measuredWithoutOverlay, keptNeighbours, plateReady, plateInView, exitInView, canvasesRestored,
      };
    } finally {
      performance.now = read;
      thaw();
      view.destroy();
      view.free();
    }
  })()`);
    for (const [name, ok] of Object.entries(report)) check.expect(`${words ? "words" : "lines"} ${name}`, ok);
  }
});
