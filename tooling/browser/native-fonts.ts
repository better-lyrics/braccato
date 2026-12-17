// BRACCATO_TEST_FONTS=Latin.woff2:Arabic.woff2 pnpm exec tsx tooling/browser/native-fonts.ts
// A default package build should include both the immediate and optional modules.
import { readFileSync } from "node:fs";
import { delimiter } from "node:path";
import { runCheck } from "./harness";

const files = process.env.BRACCATO_TEST_FONTS?.split(delimiter) ?? [];
if (files.length < 2) throw new Error("Set BRACCATO_TEST_FONTS to Latin and Arabic WOFF2 paths");
const fonts = files.map(file => readFileSync(file).toString("base64"));
runCheck(async check => {
  const report = await check.evaluate<Record<string, boolean>>(`(async () => {
    const { enableNativeText } = await import("/js/native.js");
    const core = await import("/js/renderer.js");
    const bytes = ${JSON.stringify(fonts)};
    const requests = [];
    const errors = [];
    let release;
    const pending = new Promise(done => { release = done; });
    const fetchAsset = window.fetch;
    window.fetch = async (url, options) => {
      if (!String(url).startsWith("test:")) return fetchAsset(url, options);
      requests.push(url);
      if (url === "test:1") await pending;
      if (url === "test:2") return new Response("", { status: 404 });
      return new Response(Uint8Array.from(atob(bytes[url === "test:family" ? 0 : Number(url.slice(5))]), c => c.charCodeAt(0)));
    };
    const mount = document.getElementById("mount");
    const make = () => core.createLyricsRenderer({ document, window, mount });
    const song = words => [{ startTimeMs: 0, durationMs: 4000, words,
      parts: [{ startTimeMs: 0, durationMs: 4000, words }] }];
    const wait = async () => {
      for (let i = 0; i < 7; i++) await new Promise(r => requestAnimationFrame(r));
    };
    const cold = make();
    cold.setLyrics(song("first"), { songKey: "a" });
    const original = cold.renderer;
    await enableNativeText({ fonts: [
      { url: "test:0" }, { url: "test:1", match: /[ء-ي]/ }, { url: "test:2", match: /א/ },
      { url: "test:3", match: /ລ/ }, { url: "test:family", family: "Pulse" }
    ], exclude: /缺/, onError: error => errors.push(error) });
    cold.setLyrics(song("first revised"), { songKey: "a" });
    const retained = cold.renderer === original;
    cold.setLyrics(song("second"), { songKey: "b" });
    await wait();
    const promoted = cold.renderer !== original && cold.renderer.stats().nativeText && mount.querySelectorAll("canvas").length === 1;
    cold.destroy();
    const view = make();
    view.setLyrics(song("office"));
    view.tick(1, { isPlaying: false });
    // A fresh WebGPU device can take longer than seven frames to initialize.
    // Wait for the first draw before reading back the initial text.
    for (let i = 0; i < 120 && !view.renderer.stats().drawnFrames; i++) {
      await new Promise(requestAnimationFrame);
    }
    const native = () => view.renderer.stats().nativeText;
    const ink = () => {
      const c = view.renderer.snapshot();
      return c.getContext("2d").getImageData(0,0,c.width,c.height).data.some((v,i) => i%4 === 3 && v > 64);
    };
    const checks = { retained, promoted, initial: native() && ink() && requests.length === 1 };
    view.setTheme(".blyrics--line { --blyrics-lyric-inactive-color: red; --blyrics-lyric-active-color: red; }");
    view.tick(0, { isPlaying: false });
    await wait();
    const c = view.renderer.snapshot();
    const data = c.getContext("2d").getImageData(0,0,c.width,c.height).data;
    checks.lineColor = data.some((v, i) => i%4 === 0 && v > 240 && data[i+1] < 10 && data[i+3] > 128);
    view.setTheme("");
    view.tick(1, { isPlaying: false });
    await wait();
    const line = view.lines[0].lyricElement;
    core.injectTranslation(document, line, "سلام 2024", "ar");
    await wait();
    checks.pending = !native() && ink() && requests.length === 2;
    // Concurrent views should share the first request. A response for an
    // abandoned song cannot change its replacement or touch a freed view.
    const makeOther = () => {
      const node = document.createElement("div");
      document.body.append(node);
      return core.createLyricsRenderer({ document, window, mount: node });
    };
    const other = makeOther();
    other.setLyrics(song("سلام"));
    other.setLyrics(song("缺"));
    const gone = makeOther();
    gone.setLyrics(song("سلام"));
    gone.destroy();
    release();
    await wait();
    checks.stale = !other.renderer.stats().nativeText && requests.length === 2;
    other.destroy();
    checks.upgraded = native() && ink() && view.lines[0].lyricElement === line && line.textContent.includes("سلام");
    view.setLyrics(song("א"));
    await wait();
    checks.failed = errors.length === 1 && !native() && ink();
    view.setLyrics(song("office سلام 2024"));
    await wait();
    checks.cached = native() && requests.length === 3 && ink();
    view.setTheme(".blyrics-container { --blyrics-font-family: monospace; }");
    await wait();
    checks.custom = !native() && ink();
    view.setTheme("");
    await wait();
    checks.restored = native() && ink();
    view.setLyrics(song("缺"));
    await wait();
    checks.excluded = !native() && requests.length === 3;
    view.setLyrics(song("ລາວ"));
    await wait();
    checks.dictionaryFallback = !native() && requests.length === 3 && errors.length === 1;
    view.destroy();
    const next = make();
    next.setLyrics(song("سلام"));
    await wait();
    checks.shared = next.renderer.stats().nativeText && requests.length === 3;
    const named = '.blyrics-container { --blyrics-font-family: "Pulse", sans-serif; }';
    next.setTheme(named);
    await wait();
    checks.named = next.renderer.stats().nativeText && requests.join(",") === "test:0,test:1,test:2,test:family";
    next.setTheme(named + ".blyrics--translated {font-family: serif}");
    await wait();
    checks.mixed = !next.renderer.stats().nativeText;
    next.setTheme(named);
    await wait();
    checks.reuse = next.renderer.stats().nativeText && requests.length === 4;
    next.destroy();
    window.fetch = fetchAsset;
    return checks;
  })()`);
  for (const [name, ok] of Object.entries(report)) check.expect(name, ok);
});
