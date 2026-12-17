// A busy tab, a second update and a song change while old work is pending.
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
    // Device startup can take several frames. Test which rows the renderer
    // defers after it has a viewport and a first frame to update.
    for (let i = 0; i < 120 && !view.renderer.stats().drawnFrames; i++) await frame();
    add("first");
    await frame();
    await frame();
    const deferred = !!pending && view.lines[0].parts.length === 3 && view.lines[25].parts.length === 2;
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
    for (let i = 0; i < 60 && fallbackView.lines[30].parts.length < 3; i++) await frame();
    const fallback = fallbackView.lines.every(line => line.parts.length === 3);
    fallbackView.destroy();
    return { deferred, settled, switched, cancelled, fallback };
  })()`);
  check.expect("distant timed rows wait for spare time", result.deferred);
  check.expect("latest version completes with zero idle time and preserves timing edits", result.settled);
  check.expect("old work cannot reach another song", result.switched);
  check.expect("destroy cancels outstanding work", result.cancelled);
  check.expect("work also completes without requestIdleCallback", result.fallback);
});
