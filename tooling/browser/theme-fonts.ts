// BRACCATO_TEST_FONT=Latin.woff2 pnpm exec tsx tooling/browser/theme-fonts.ts
import { readFileSync } from "node:fs";
import { runCheck } from "./harness";

const file = process.env.BRACCATO_TEST_FONT;
if (!file) throw new Error("Set BRACCATO_TEST_FONT to a variable Latin WOFF2 path");
const font = readFileSync(file).toString("base64");

runCheck(async check => {
  const report = await check.evaluate<Record<string, boolean>>(`(async () => {
    const core = await import("/js/renderer.js");
    const bytes = Uint8Array.from(atob("${font}"), c => c.charCodeAt(0));
    const cdn = "https://fonts.example.invalid";
    const styles = "https://styles.example.invalid";
    const family = '.blyrics-container { --blyrics-font-family: "Wave", sans-serif; --blyrics-font-weight: 500; }';
    const face = (path, descriptors = "", host = cdn) =>
      '@font-face { font-family: Wave; src: url("' + host + '/' + path + '") format("woff2"); ' + descriptors + ' }';
    const request = window.fetch;
    let release;
    const pending = new Promise(resolve => { release = resolve });
    const requests = [], errors = [];
    let anonymous = true;
    window.fetch = async (url, options) => {
      if (url === "test:default") return new Response(bytes);
      if (!String(url).includes(".invalid")) return request(url, options);
      requests.push(url);
      anonymous &&= options.credentials === "omit" && options.referrerPolicy === "no-referrer" &&
        options.redirect === "error" && options.mode === "cors";
      if (url === styles + "/family") return new Response(face("static"));
      if (url === cdn + "/slow") await pending;
      if (url === cdn + "/missing") return new Response("", { status: 404 });
      if (url === cdn + "/huge") return new Response(bytes, { headers: { "content-length": "6000000" } });
      if (url === cdn + "/broken") return new Response("broken");
      return new Response(bytes);
    };
    const setup = themeFonts => core.load(undefined,{
      fonts: [{ url: "test:default" }], themeFonts, onError: e => errors.push(e)
    });
    const make = () => core.createLyricsRenderer({ document, window, mount: document.getElementById("mount") });
    const song = [{ words: "office", startTimeMs: 0, durationMs: 3000 }];
    const wait = async () => {
      for (let i = 0; i < 8; i++) await new Promise(requestAnimationFrame);
    };
    await setup();
    const first = make();
    first.setTheme(face("disabled") + family);
    first.setLyrics(song);
    await wait();
    const checks = { optIn: first.renderer.fontCount===1 && !requests.length };
    first.destroy();
    await setup({fontOrigins:[cdn], stylesheetOrigins:[styles]});
    const view = make();
    const remote = () => view.renderer.fontCount===2;
    const ink = () => {
      const c = view.renderer.snapshot();
      return c.getContext("2d").getImageData(0,0,c.width,c.height).data.some((v,i) => i%4 === 3 && v > 64);
    };
    const direct = face("slow", "font-weight: 100 900; unicode-range: U+0-FF;") +
      face("arabic", "font-weight: 100 900; unicode-range: U+600-6FF;") +
      face("bold", "font-weight: 700;") + family;
    view.setTheme(direct.replace('"Wave"', '"Ignored"'),{
      rules:[{conditions:["paused"],values:{"--blyrics-font-family":"Wave","--blyrics-font-weight":"500"}}],
      host:{mode:"scroll",root:10,fullscreen:false},playing:false,sync:"synced"
    });
    checks.lazy = !requests.length;
    view.setLyrics(song);
    view.tick(1, { isPlaying: false });
    await wait();
    checks.subsets = requests.join() === cdn + "/slow" && !remote() && ink();
    view.setTheme(face("other", "", cdn + ".invalid") + family);
    release();
    await wait();
    checks.stale = !remote() && requests.length === 1;
    view.setTheme(direct);
    await wait();
    checks.cached = remote() && ink() && requests.length === 1;
    const imported = '@import url("' + styles + '/family");' + family;
    view.setTheme(imported);
    await wait();
    checks.imported = remote() && requests.slice(1).join() === [styles + "/family", cdn + "/static"].join();
    for (const path of ["missing", "huge", "broken"]) {
      view.setTheme(face(path) + family);
      await wait();
      checks[path] = !remote() && ink() && requests.at(-1) === cdn + "/" + path;
    }
    checks.guards = anonymous && errors.length === 3;
    view.destroy();
    const next = make();
    next.setTheme(imported);
    next.setLyrics(song);
    await wait();
    checks.shared = next.renderer.fontCount===2 && requests.length === 6;
    next.destroy();
    window.fetch = request;
    return checks;
  })()`);
  for (const [name, ok] of Object.entries(report)) check.expect(name, ok);
});
