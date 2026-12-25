// A busy tab, a second update, a song change and a seek while old work is pending.
// pnpm exec tsx tooling/browser/idle-layout.ts
import { runCheck } from "./harness";

runCheck(async check => {
  const result = await check.evaluate<Record<string, boolean>>(`(async () => {
    const core = await import("/js/renderer.js");
    const mount = document.getElementById("mount");
    const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
    const view = core.createLyricsRenderer({ document, window, mount });
    const song = Array.from({length: 32}, (_, i) => {
      const startTimeMs = i * 1000;
      return { words: "One two", startTimeMs, durationMs: 1000, parts: [
        { words: "One ", startTimeMs, durationMs: 500 },
        { words: "two", startTimeMs: startTimeMs + 500, durationMs: 500 }
      ] };
    });
    let pending;
    window.requestIdleCallback = callback => {
      if (pending) throw new Error("idle work scheduled twice");
      pending = callback;
      return 1;
    };
    window.cancelIdleCallback = () => pending = undefined;
    function runIdle() {
      const callback = pending;
      pending = undefined;
      callback?.({ timeRemaining: () => 0, didTimeout: true });
    }
    const add = text => {
      for (const [i, line] of view.lines.entries()) {
        core.injectRomanization(document, line.lyricElement, line, text,
          [{words: text, startTimeMs: i * 1000, durationMs: 1000}]);
      }
    };
    view.setLyrics(song);
    // Only check deferred work once the device has drawn the first frame.
    for (let i = 0; i < 120 && !view.renderer.stats().drawnFrames; i++) await frame();
    add("first");
    await frame();
    await frame();
    const deferred = !mount.querySelector(".blyrics--word") && view.lines.every(line=>line.parts.length>=2);
    view.lines[25].parts[1].time = 25.25;
    add("second");
    await frame();
    await frame();
    for (let i = 0; i < 60 && view.lines[30].parts.length < 3; i++) {
      runIdle();
      await frame();
    }
    const settled = view.lines.every(line => line.parts.length === 3 &&
      line.parts[2].lyricElement.textContent === "second") && view.lines[25].parts[1].time === 25.25;
    add("third");
    await frame();
    await frame();
    view.setLyrics(song.slice(0, 1), { songKey: "next" });
    runIdle();
    await frame();
    const switched = view.lines.length === 1 && view.lines[0].parts.length === 2 && view.renderer.stats().quads > 0;
    add("final");
    await frame();
    await frame();
    const waiting = !!pending;
    view.destroy();
    const cancelled = waiting && !pending;
    window.requestIdleCallback = undefined;
    const fallbackView = core.createLyricsRenderer({ document, window, mount });
    fallbackView.setLyrics(song);
    await frame();
    for (const line of fallbackView.lines) {
      core.injectRomanization(document, line.lyricElement, line, "fallback", [song[0].parts[0]]);
    }
    for (let i = 0; i < 300 && !fallbackView.renderer.stats().drawnFrames; i++) await frame();
    for (let i = 0; i < 60 && fallbackView.lines[30].parts.length < 3; i++) await frame();
    const fallback = fallbackView.lines.every(line => line.parts.length === 3);
    fallbackView.destroy();
    return { deferred, settled, switched, cancelled, fallback };
  })()`);
  check.expect("distant rows have timing metadata without word DOM", result.deferred);
  check.expect("latest version completes with zero idle time and preserves timing edits", result.settled);
  check.expect("old work cannot reach another song", result.switched);
  check.expect("destroy cancels outstanding work", result.cancelled);
  check.expect("work also completes without requestIdleCallback", result.fallback);
  const drawn = await check.evaluate<{ waited: boolean; lines: number; blank: number[] }>(`(async () => {
    let pending;
    window.requestIdleCallback = callback => { pending = callback; return 1 };
    window.cancelIdleCallback = () => { pending = undefined };
    const frames = async count => {
      for (let i = 0; i < count; i++) await new Promise(resolve => requestAnimationFrame(resolve));
    };
    start({ playing: false, lines: 200, at: 160 });
    // Lines are laid out ahead only once the renderer can draw.
    for (let i = 0; i < 300 && !pending; i++) await frames(1);
    await frames(30);
    const waited = !!pending;
    // Every look at the clock finds it later: time enough to lay a line out, but not to draw it.
    const clock = performance.now;
    let late = 0;
    performance.now = () => clock() + (late += 0.6);
    pending?.({ timeRemaining: () => 10, didTimeout: false });
    performance.now = clock;
    seek(100);
    await frames(10);
    seek(-100);
    await frames(10);
    const seen = new Set(), inked = new Set();
    for (const by of [0, -500, -500, 1500, 500]) {
      scrollByReader(by);
      // Until the blur of the lines around it no longer reaches into a blank one.
      await new Promise(resolve => setTimeout(resolve, 700));
      const canvas = snapshot();
      const { data, width, height } = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height);
      const { top } = document.querySelector("canvas").getBoundingClientRect();
      for (const line of document.querySelectorAll(".blyrics--line")) {
        const box = line.getBoundingClientRect();
        const [from, to] = [box.top - top, box.bottom - top].map(y => Math.round(y * devicePixelRatio) * width * 4);
        if (box.height === 0 || from < 0 || to > data.length || box.top < 0 || box.bottom > 700) continue;
        const index = Number(line.dataset.lineNumber);
        seen.add(index);
        for (let i = from + 3; i < to; i += 4) if (data[i] > 20) { inked.add(index); break }
      }
    }
    return { waited, lines: seen.size, blank: [...seen].filter(index => !inked.has(index)) };
  })()`);
  check.expect(
    "a line laid out ahead of a seek is drawn when it comes back",
    drawn.waited && drawn.lines > 15 && drawn.blank.length === 0,
    `${drawn.lines} lines, blank: ${drawn.blank}`
  );
});
