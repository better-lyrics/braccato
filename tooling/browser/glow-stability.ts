// A stationary word should lose its halo smoothly as the blur shrinks.
// Isolate the red glow from the black letters and measure its total light.
import { runReport } from "./harness";

runReport(`
    const view = new Renderer(mount);
    view.setFonts([window.fixtureFont]);
    try {
      view.setTheme(".blyrics-container { --blyrics-font-size: 42px; --blyrics-line-blur: 0; " +
        "--blyrics-lyric-active-color: black; --blyrics-lyric-inactive-color: black; --blyrics-glow-color: red; " +
        "--blyrics-animate-word-wobble: 0; --blyrics-animate-highlight-swipe: 0; " +
        "--blyrics-highlight-glow-radius-from: 32px; --blyrics-highlight-glow-min-duration: 4s; " +
        "--blyrics-highlight-glow-easing: linear; }");
      const part = { words: "Flicker", startTimeMs: 0, durationMs: 100 };
      view.setLyrics([{ ...part, durationMs: 7000, parts: [part] }], {});
      view.setTime(1, false);
      await firstFrame(() => view);
      const light = time => {
        view.setTime(time, false);
        const data = pixels(view);
        let sum = 0;
        for (let i = 0; i < data.length; i += 4) sum += (data[i] - data[i+1]) * data[i+3];
        return sum;
      };
      // Shrink by a quarter CSS pixel per frame, well after the sweep.
      const samples = Array.from({ length: 25 }, (_, i) => light(1.25 + i / 32));
      return {
        "the halo is visible and shrinking": samples[0] > samples.at(-1) && samples.at(-1) > 0,
        "the halo never flashes as it shrinks": samples.every((v, i) => !i || Math.abs(v / samples[i-1] - 1) < 0.05),
      };
    } finally {
      view.destroy();
      view.free();
    }
`);
