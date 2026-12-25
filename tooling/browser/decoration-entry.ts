// The original words and the translation must stay visible on the first frame of a late
// romanization. Run with pnpm exec tsx tooling/browser/decoration-entry.ts [path/to/core-rs].
import { runCheck, sleep } from "./harness";

runCheck(async check => {
  await check.evaluate(`(async () => {
    const core = await import("/js/renderer.js");
    const mount = document.getElementById("mount");
    const view = core.createLyricsRenderer({ document, window, mount });
    view.setTheme("", {
      rules: [{ conditions: [], values: {
        "--blyrics-font-size": "30px",
        "--blyrics-translated-color": "rgb(255,0,0)",
        "--blyrics-lyric-inactive-color": "rgb(0,255,0)",
        "--blyrics-romanized-color": "blue",
      }}],
      playing: false, sync: "synced", host: { mode: "scroll", root: 16 },
    });
    view.setLyrics([{ words: "A line in green", startTimeMs: 0, durationMs: 3000 }]);
    const line = view.lines[0];
    window.checkTimed = async () => {
      const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
      const part = (words, startTimeMs) => ({ words, startTimeMs, durationMs: 500 });
      view.setLyrics([{ words: "One two", startTimeMs: 0, durationMs: 1000,
        parts: [part("One ", 0), part("two", 500)] }], { songKey: "timed" });
      await frame();
      const main = view.lines[0], el = main.lyricElement, word = main.parts[0].lyricElement;
      const matches = (n, text) => {
        const current = view.lines[0];
        return current.parts.length === n && current.parts[0].lyricElement === word &&
          current.parts[1].time === 0.5 && el.textContent.trim() === (text ? "One two\\n"+text : "One two") &&
          !el.querySelector(".blyrics--word");
      };
      core.injectRomanization(document, el, main, "ichi ni", [part("ichi ", 0), part("ni", 500)]);
      await frame();
      const added = matches(4, "ichi ni") && main.parts[3].time === 0.5;
      core.injectRomanization(document, el, main, "ichi", [part("ichi", 0)]);
      await frame();
      const replaced = matches(3, "ichi");
      core.removeRomanization(el);
      await frame();
      const removed = matches(2, "");
      view.destroy();
      return { added, replaced, removed };
    };
    core.injectTranslation(document, line.lyricElement, "Une ligne en rouge", "fr");
    window.firstPicture = async () => {
      for (let i = 0; i < 300 && !view.renderer.stats().drawnFrames; i++) await new Promise(requestAnimationFrame);
    };
    window.addRomanization = () => {
      freeze();
      core.injectRomanization(document, line.lyricElement, line, "Ao no uta");
    };
    window.removeDecorations = () => {
      core.removeRomanization(line.lyricElement);
      core.removeTranslation(line.lyricElement);
    };
  })()`);
  // The first picture takes as long as the graphics driver does, and the translation fades in with it.
  await check.evaluate("firstPicture()");
  await sleep(800);
  await check.evaluate("addRomanization()");
  await sleep(200);
  // Read the composited pixels. The DOM text is transparent even when the canvas shows it.
  async function colours() {
    const png = await check.screenshot();
    return check.evaluate<number[]>(`(async () => {
      const image = await createImageBitmap(await (await fetch("data:image/png;base64,${png}")).blob());
      const ctx = new OffscreenCanvas(image.width, image.height).getContext("2d");
      ctx.drawImage(image, 0, 0);
      const { data } = ctx.getImageData(0, 0, image.width, image.height);
      const counts = [0, 0, 0];
      for (let i = 0; i < data.length; i += 4) {
        for (let c = 0; c < 3; c++) {
          if (data[i+c] > 160 && data[i+(c+1)%3] < 80 && data[i+(c+2)%3] < 80) counts[c]++;
        }
      }
      return counts;
    })()`);
  }
  const [red, green, blue] = await colours();
  check.expect("translation and words stay on screen as romanization starts", red > 0 && green > 0 && blue === 0);
  await check.evaluate("thaw()");
  await sleep(600);
  const settled = await colours();
  check.expect(
    "all three rows are visible once settled",
    settled.every(n => n > 0),
    JSON.stringify(settled)
  );
  await check.evaluate("removeDecorations()");
  await sleep(600);
  const [removed, original, romanization] = await colours();
  check.expect("removing both leaves the lyric", removed === 0 && original > 0 && romanization === 0);
  const timed = await check.evaluate<Record<string, boolean>>("checkTimed()");
  for (const [step, ok] of Object.entries(timed))
    check.expect(`timed romanization ${step} with original words intact`, ok);
});
