// Keep ticking a settled line, then cross its boundaries in both directions.
import { runCheck } from "./harness";

runCheck(async check => {
  const report = await check.evaluate<Record<string, boolean>>(`(async () => {
    const core = await import("/pkg/braccato_core_rs.js");
    const view = new core.Renderer(document.getElementById("mount"));
    const frame = () => new Promise(requestAnimationFrame);
    const read = performance.now;
    try {
      view.setTheme(".blyrics-container { --blyrics-font-size: 36px; --blyrics-highlight-glow-min-duration: 1s; }");
      view.setLyrics(Array.from({ length: 4 }, (_, i) => ({
        words: "Hold still " + i, startTimeMs: i * 8000, durationMs: 8000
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
        frozenAt += 17;
        view.setSnapshot(seconds, true, Date.now());
        await frame();
      };
      const painted = () => {
        const { fields, frames } = view.takeProfile();
        if (!frames.length) throw Error("no callback");
        return frames[frames.length - fields.length + fields.indexOf("paint")] > 0;
      };
      for (let i = 0; i < 14; i++) await tick(3 + i * .017);
      const held = !painted();
      const draws = view.stats().drawnFrames;
      await tick(8.1);
      const entered = painted() && view.stats().drawnFrames > draws;
      await tick(8.117);
      const animating = painted();
      await tick(3.3);
      const rewound = painted();
      frozenAt += 1500;
      for (let i = 0; i < 14; i++) await tick(4.817 + i * .017);
      const heldAgain = !painted();
      view.relayout();
      await tick(5.055);
      const refreshed = painted();
      return { held, entered, animating, rewound, heldAgain, refreshed };
    } finally {
      performance.now = read;
      thaw();
      view.destroy();
      view.free();
    }
  })()`);
  for (const [name, ok] of Object.entries(report)) check.expect(name, ok);
});
