// BRACCATO_TEST_FONT=Latin.woff2 pnpm exec tsx tooling/browser/theme-fonts.ts
import { runReport, testFont } from "./harness";

runReport(`
    const core = await import("/js/renderer.js");
    const bytes = Uint8Array.from(atob("${testFont()}"), c => c.charCodeAt(0));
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
    const make = () => core.createLyricsRenderer({ document, window, mount });
    const song = [{ words: "office", startTimeMs: 0, durationMs: 3000 }];
    const bare = new Renderer(mount);
    bare.setLyrics(song, {});
    bare.setTime(1, false);
    const visible = () => {
      const line = mount.querySelector(".blyrics--line");
      return line.textContent === "office" && line.offsetHeight > 10 &&
        getComputedStyle(line).color !== "rgba(0, 0, 0, 0)" && getComputedStyle(bare.canvas).display === "none";
    };
    const transcript = mount.querySelector(".blyrics--line");
    const checks = { grace: transcript.textContent === "office" && !visible() };
    await new Promise(resolve => setTimeout(resolve, 450));
    checks.waiting = bare.fontCount === 0 && !bare.stats().drawnFrames && visible();
    bare.setFonts([window.fixtureFont]);
    await firstFrame(() => bare);
    checks.started = bare.fontCount === 1 && bare.stats().drawnFrames > 0;
    bare.setLayout("stage");
    bare.setFonts([]);
    checks.paused = !visible();
    await new Promise(resolve => setTimeout(resolve, 450));
    checks.cleared = bare.fontCount === 0 && visible();
    bare.setFonts([window.fixtureFont]);
    await wait(8);
    checks.resumed = bare.stats().drawnFrames > 0 && getComputedStyle(bare.canvas).display !== "none";
    bare.destroy();
    await setup();
    const first = make();
    first.setTheme(face("disabled") + family);
    first.setLyrics(song);
    await wait(8);
    checks.optIn = first.renderer.fontCount===1 && !requests.length;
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
    await firstFrame(() => view.renderer);
    await wait(8);
    checks.subsets = requests.join() === cdn + "/slow" && !remote() && ink();
    view.setTheme(face("other", "", cdn + ".invalid") + family);
    release();
    await wait(8);
    checks.stale = !remote() && requests.length === 1;
    view.setTheme(direct);
    await wait(8);
    checks.cached = remote() && ink() && requests.length === 1;
    const imported = '/* header */ '.repeat(48) + '@import url("' + styles + '/family");' + '/* section */ '.repeat(48) + family;
    view.setTheme(imported);
    await wait(8);
    checks.imported = remote() && requests.slice(1).join() === [styles + "/family", cdn + "/static"].join();
    for (const path of ["missing", "huge", "broken"]) {
      view.setTheme(face(path) + family);
      await wait(8);
      checks[path] = !remote() && ink() && requests.at(-1) === cdn + "/" + path;
    }
    checks.guards = anonymous && errors.length === 3;
    view.destroy();
    const next = make();
    next.setTheme(imported);
    next.setLyrics(song);
    await wait(8);
    checks.shared = next.renderer.fontCount===2 && requests.length === 6;
    next.destroy();
    let resolveSlice, resolveRemote;
    const webFont = new Promise(resolve => { resolveRemote = resolve; });
    const slice = new Promise(resolve => { resolveSlice = resolve; });
    await core.load(undefined, {
      fonts: [{url: "test:default"}],
      themeFonts: {fontOrigins: [cdn]},
      readThemeFont: () => webFont,
      subsets: text => text.includes("missing") ? ["missing"] : text.includes("second") ? ["slow"] : [],
      readSubset: id => id === "slow" ? slice : Promise.reject(new Error("offline")),
    });
    const changing = make();
    changing.setLyrics(song, { songKey: "first" });
    await firstFrame(() => changing.renderer);
    const player = changing.renderer;
    await wait(10);
    const fallback = () => player.container.hasAttribute("data-waiting-for-fonts");
    const before = player.stats().drawnFrames;
    changing.setLyrics([{...song[0], words: "second"}], { songKey: "second", slide: true });
    checks.startedSlide = player.container.hasAttribute("data-song-transition");
    await new Promise(resolve => setTimeout(resolve, 450));
    const line = player.container.querySelector(".blyrics--line");
    checks.slowSubset = !player.container.hasAttribute("data-song-transition") && fallback() && getComputedStyle(line).opacity !== "0" && line.textContent.includes("second");
    resolveSlice(bytes);
    await wait(8);
    checks.replaced = getComputedStyle(player.canvas).visibility === "visible" && player.fontCount === 2 && !fallback() && player.stats().drawnFrames > before;
    changing.setLyrics([{...song[0], words: "missing"}]);
    await wait(2);
    checks.failure = fallback();
    changing.setLyrics(song);
    await wait(8);
    checks.fresh = !fallback() && player.fontCount === 1;
    changing.setTheme(face("late", "unicode-range: U+005A;") + family);
    changing.setLyrics([{...song[0], words: "Zero"}], { songKey: "third", slide: true });
    await new Promise(resolve => setTimeout(resolve, 300));
    checks.slowTheme = player.container.hasAttribute("data-song-transition") &&
      !player.container.hasAttribute("data-fonts-pending") && !fallback() && player.fontCount === 1;
    resolveRemote(bytes);
    await wait(8);
    checks.themeArrived = player.fontCount === 2 && !fallback();
    changing.destroy();
    window.fetch = request;
    return checks;
`);
