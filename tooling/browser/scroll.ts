// pnpm bench:scroll [path/to/core-rs]. Follow playback, then scroll through fresh lines and back.
import { runCheck } from "./harness";

const runs = Number(process.env.RUNS ?? 3);
const step = Number(process.env.STEP_MS ?? 600);
if (![runs, step].every(value => Number.isSafeInteger(value) && value > 0))
  throw new Error("Expected positive RUNS and STEP_MS");

runCheck(async check => {
  const samples = await check.evaluate<Record<string, number>[]>(`(async () => {
    const core = await import("/js/renderer.js");
    const scroller = document.getElementById("scroller");
    scroller.style.cssText = "width:490px;height:580px;overflow:auto;overflow-anchor:none";
    const mount = document.getElementById("mount");
    mount.style.setProperty("--blyrics-font-size", "30px");
    let view;
    const step = ${step};
    const lyrics = Array.from({ length: 120 }, (_, i) => {
      const words = (i % 3 ? "A little light across the water in the morning " : "Morning light ") + i;
      return { words, startTimeMs: i * step, durationMs: step,
        parts: words.split(" ").map((word, j) => ({
          words: word + " ", startTimeMs: i * step + j * step / 10, durationMs: step / 10
        })) };
    });
    const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
    const results = [];
    async function scroll(name, delta) {
      await frame();
      view.renderer.setProfiling(true);
      let peak = view.renderer.stats().textureBytes, growths = 0;
      let previous = await frame(), idle = 0, idleMax = 0;
      const start = previous;
      const gaps = [];
      while (delta ? gaps.length < 120 : previous - start < step * 10) {
        if (delta) scroller.scrollTop += delta;
        const now = await frame();
        gaps.push(now - previous);
        previous = now;
        const { maxIdleMs: ms = 0, textureBytes } = view.renderer.stats();
        if (textureBytes > peak) growths++;
        peak = Math.max(peak, textureBytes);
        idle += ms;
        idleMax = Math.max(idleMax, ms);
      }
      const { fields, frames } = view.renderer.takeProfile();
      view.renderer.setProfiling(false);
      const column = key => frames.filter((_, i) => i % fields.length === fields.indexOf(key));
      const cpu = column("total").sort();
      const sum = xs => xs.reduce((a, b) => a + b, 0);
      if (!cpu.length || !view.renderer.stats().quads) throw Error("No frames during scroll");
      const sample = { fps: gaps.length * 1000 / sum(gaps), gap: Math.max(...gaps),
        slow: gaps.filter(t => t > 25).length, p99: cpu[Math.floor(cpu.length * .99)],
        overBudget: cpu.filter(t => t > 1000 / 240).length, cpu: sum(cpu), idle, idleMax,
        peakMiB: peak / 1048576, growths,
        prepare: sum(column("prepare")), raster: sum(column("raster")) };
      return Object.fromEntries(Object.entries(sample).map(([key, value]) => [name + " " + key, value]));
    }
    for (let i = 0; i < ${runs}; i++) {
      view = core.createLyricsRenderer({ document, window, mount, host: { getScrollElement: () => scroller } });
      const report = () => view.noteUserScroll();
      scroller.addEventListener("scroll", report);
      scroller.scrollTop = 0;
      view.setLyrics(lyrics, {songKey: "scroll" + i});
      for (const line of view.lines) {
        core.injectTranslation(document, line.lyricElement, "Une lumière sur l’eau au matin", "fr");
        core.injectRomanization(document, line.lyricElement, line, "Asa no mizube ni hikaru akari");
      }
      const started = performance.now();
      const tick = () => view.tick((performance.now() - started) / 1000, {
        isPlaying: true, smoothScroll: true, eventCreationTime: Date.now()
      });
      tick();
      const ticker = setInterval(tick, 50);
      await new Promise(done => setTimeout(done, 1000));
      const auto = await scroll("auto", 0);
      if (scroller.scrollTop < 1000 || view.container.classList.contains("blyrics-user-scrolling"))
        throw Error("Playback failed to advance the scroll");
      const down = await scroll("down", 64);
      if (scroller.scrollTop < 7000) throw Error("Scroll interrupted");
      const up = await scroll("up", -64);
      clearInterval(ticker);
      results.push({ ...auto, ...down, ...up });
      scroller.removeEventListener("scroll", report);
      view.destroy();
    }
    return results;
  })()`);
  console.log(`${runs} runs at ${step} ms per line, median [min, max]. Times in ms.`);
  for (const name of Object.keys(samples[0])) {
    const values = samples.map(s => s[name]).sort((a, b) => a - b);
    console.log(
      name.padEnd(20),
      ((values[Math.floor(runs / 2)] + values[Math.floor((runs - 1) / 2)]) / 2).toFixed(1),
      `[${values[0].toFixed(1)}, ${values[runs - 1].toFixed(1)}]`
    );
  }
});
