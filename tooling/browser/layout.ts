// pnpm bench:layout [path/to/core-rs]    LINES=100 RUNS=3 CHROME_PATH=...
// Unlike the playback benchmark, include the first frames. Run against a saved build (js/ and
// pkg/) on the same machine. Headless Chrome uses a software GPU, so compare renderer CPU too.
import { runCheck } from "./harness";

const count = Number(process.env.LINES ?? 100);
const runs = Number(process.env.RUNS ?? 3);
if (![count, runs].every(n => Number.isSafeInteger(n) && n > 0)) throw new Error("Expected positive LINES and RUNS");

const measure = `(async () => {
  const core = await import("/js/renderer.js");
  const scroller = document.getElementById("scroller");
  const mount = document.getElementById("mount");
  const view = core.createLyricsRenderer({ document, window, mount, host: { getScrollElement: () => scroller } });
  const lyrics = Array.from({ length: ${count} }, (_, i) => {
    const words = "A little light across the water in the morning " + i;
    return { words, startTimeMs: i * 3000, durationMs: 3000,
      parts: words.split(" ").map((word, j) => ({
        words: word + " ", startTimeMs: i * 3000 + j * 300, durationMs: 300
      })) };
  });
  const size = full => {
    scroller.style.width = full ? "840px" : "490px";
    scroller.style.height = full ? "760px" : "580px";
    mount.style.setProperty("--blyrics-font-size", full ? "44px" : "30px");
  };
  size(false);
  mount.style.transition = "none";
  mount.style.transform = "translateY(580px)";
  mount.getBoundingClientRect();
  const frame = () => new Promise(resolve => requestAnimationFrame(() => resolve(performance.now())));
  const results = {};
  async function sample(name, change) {
    await frame();
    view.renderer?.stats();
    const start = performance.now();
    change();
    const sync = performance.now() - start;
    const budget = 1000 / 240;
    let overBudget = 0, maxIdle;
    let previous = start, firstDraw, firstVisible, worst = 0, maxCPU = 0, frames = 0;
    do {
      const now = await frame();
      const stats = view.renderer.stats();
      maxCPU = Math.max(maxCPU, stats.maxCpuMs);
      if (stats.maxIdleMs !== undefined) maxIdle = Math.max(maxIdle ?? 0, stats.maxIdleMs);
      if (stats.maxCpuMs > budget) overBudget++;
      if (stats.quads > 0) {
        firstDraw ??= now - start;
        if (name === "load" && firstVisible === undefined) {
          const word = mount.querySelector(".blyrics--line").getBoundingClientRect();
          if (word.top < scroller.getBoundingClientRect().bottom) firstVisible = now - start;
        }
      }
      worst = Math.max(worst, now - previous);
      previous = now;
      frames++;
      // The first load waits for the device and its shaders, which takes a software GPU a while.
    } while (previous - start < 800 || frames < 3 || (firstDraw === undefined && previous - start < 10000));
    if (firstDraw === undefined) throw new Error(name + ": no lyrics drawn");
    if (name === "load" && firstVisible === undefined) throw new Error("Lyrics never entered the viewport");
    results[name] = { sync, maxCPU, ...(maxIdle === undefined ? {} : { maxIdle }),
      overBudget, worstGap: worst, fps: frames * 1000 / (previous - start),
      ...(name === "load" ? { firstDraw, firstVisible } : {}) };
  }
  await sample("load", () => {
    view.setLyrics(lyrics, { songKey: "bench" });
    requestAnimationFrame(() => {
      mount.style.transition = "transform 0.6s cubic-bezier(0.22,1,0.36,1)";
      mount.style.transform = "translateY(0)";
    });
    view.tick(0, { isPlaying: true, eventCreationTime: Date.now() });
    view.relayout();
  });
  await sample("translation", () => {
    for (const line of view.lines) core.injectTranslation(document, line.lyricElement, "Une lumière sur l’eau au matin", "fr");
  });
  await sample("romanization", () => {
    for (const line of view.lines) core.injectRomanization(document, line.lyricElement, line, "Asa no mizube ni hikaru akari");
  });
  await sample("expand", () => size(true));
  await sample("shrink", () => size(false));
  // Exercise a resize with a long stretch of offscreen text above the current line.
  const middle = Math.floor(lyrics.length / 2);
  view.tick(middle * 3, { isPlaying: true, smoothScroll: false, eventCreationTime: Date.now() });
  await new Promise(done => setTimeout(done, 1200));
  await sample("midSongExpand", () => size(true));
  await sample("timedRomanization", () => {
    for (const [i, line] of view.lines.entries()) {
      const parts = lyrics[i].parts.map((part, j) => ({ ...part, words: j % 2 ? "hikari " : "asa " }));
      core.injectRomanization(document, line.lyricElement, line, "asa hikari", parts);
    }
  });
  // A fast frame is only useful if the work completes, including rows far below the fold.
  const timeout = performance.now() + 5000;
  while (view.lines.some(line=>line.parts.length!==lyrics[0].parts.length*2)) {
    if (performance.now() > timeout) throw new Error("Timed romanizations did not finish");
    await frame();
  }
  view.destroy();
  return results;
})()`;

runCheck(async check => {
  const samples: Record<string, number[]> = {};
  for (let i = 0; i < runs; i++) {
    const result = await check.evaluate<Record<string, Record<string, number>>>(measure);
    for (const [name, row] of Object.entries(result)) {
      for (const [metric, value] of Object.entries(row)) (samples[`${name} ${metric}`] ??= []).push(value);
    }
  }
  console.log(
    `${count} lines, ${runs} runs. Milliseconds except fps and overBudget (callbacks over 4.17 ms), median [min, max]`
  );
  for (const [name, values] of Object.entries(samples)) {
    values.sort((a, b) => a - b);
    const median = (values[Math.floor((runs - 1) / 2)] + values[Math.floor(runs / 2)]) / 2;
    console.log(name.padEnd(24), median.toFixed(1), `[${values[0].toFixed(1)}, ${values[runs - 1].toFixed(1)}]`);
  }
});
