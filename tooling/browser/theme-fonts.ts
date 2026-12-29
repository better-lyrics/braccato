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
      if (url === "test:family") {
        await new Promise(resolve => setTimeout(resolve, 120));
        return new Response(bytes);
      }
      if (url === "test:gone") return new Response("", { status: 404 });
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
    // How many frames a new device takes until it draws is up to the graphics driver.
    const drawn = async renderer => {
      for (let i = 0; i < 300 && !renderer.stats().drawnFrames; i++) await wait(1);
    };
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
    await new Promise(resolve => setTimeout(resolve, 1500));
    checks.patient = !visible();
    await new Promise(resolve => setTimeout(resolve, 11000));
    checks.waiting = bare.fontCount === 0 && !bare.stats().drawnFrames && visible();
    bare.setFonts([window.fixtureFont]);
    await drawn(bare);
    checks.started = bare.fontCount === 1 && bare.stats().drawnFrames > 0;
    bare.setLayout("stage");
    bare.setFonts([]);
    checks.paused = !visible();
    bare.setFonts([], false, true);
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
    await drawn(view.renderer);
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
    let resolveSlice;
    let flaky = 0;
    const slice = new Promise(resolve => { resolveSlice = resolve; });
    await core.load(undefined, {
      fonts: [{url: "test:default"}],
      subsets: text => ["missing", "flaky", "stuck"].filter(id => text.includes(id)).concat(text.includes("second") ? ["slow"] : [], text.includes("訳") ? ["missing"] : [], text.includes("遅") ? ["stuck"] : [], text.includes("壊") ? ["damaged"] : []),
      readSubset: async id => {
        if (id === "slow") return slice;
        if (id === "damaged") return new Uint8Array(64);
        if (id === "stuck") return new Promise(() => {});
        if (id === "flaky" && flaky++) return bytes;
        throw new Error("offline");
      },
    });
    const changing = make();
    changing.setLyrics(song);
    const player = changing.renderer;
    await drawn(player);
    await wait(10);
    const fallback = () => player.container.hasAttribute("data-waiting-for-fonts");
    const before = player.stats().drawnFrames;
    changing.setLyrics([{...song[0], words: "second"}]);
    await new Promise(resolve => setTimeout(resolve, 450));
    checks.held = before > 0 && getComputedStyle(player.canvas).visibility === "hidden" && !fallback();
    resolveSlice(bytes);
    await wait(8);
    checks.replaced = getComputedStyle(player.canvas).visibility === "visible" && player.fontCount === 2 && !fallback() && player.stats().drawnFrames > before;
    changing.setLyrics([{...song[0], words: "missing 歌詞歌詞歌詞歌詞"}]);
    await wait(2);
    checks.retrying = !fallback();
    await new Promise(resolve => setTimeout(resolve, 4500));
    checks.failure = !fallback() && player.fontCount === 1 && getComputedStyle(player.canvas).visibility === "visible";
    changing.setLyrics(song);
    await wait(8);
    checks.fresh = !fallback() && player.fontCount === 1;
    let sawText = false;
    const watcher = new MutationObserver(() => { sawText ||= fallback(); });
    watcher.observe(player.container, { attributeFilter: ["data-waiting-for-fonts"] });
    changing.setLyrics([{...song[0], words: "flaky"}]);
    await new Promise(resolve => setTimeout(resolve, 900));
    checks.recovered = !sawText && player.fontCount === 2 && getComputedStyle(player.canvas).visibility === "visible";
    changing.setLyrics(song);
    await wait(8);
    core.injectTranslation(document, changing.lines[0].lyricElement, "訳", "ja");
    await new Promise(resolve => setTimeout(resolve, 4500));
    checks.translationFailed = !sawText && getComputedStyle(player.canvas).visibility === "visible";
    const shown = () => !sawText && player.fontCount === 1 && getComputedStyle(player.canvas).visibility === "visible";
    for (const text of ["訳", "遅", "壊"]) {
      changing.setLyrics([{...song[0], words: "office " + text.codePointAt(0)}]);
      core.injectTranslation(document, changing.lines[0].lyricElement, text, "ja");
      await new Promise(resolve => setTimeout(resolve, 1300));
      checks["translation " + text] = shown();
    }
    window.dispatchEvent(new Event("online"));
    const online = Object.getOwnPropertyDescriptor(Navigator.prototype, "onLine");
    Object.defineProperty(Navigator.prototype, "onLine", { configurable: true, get: () => false });
    changing.setLyrics([{...song[0], words: "missing 歌詞歌詞歌詞歌詞"}]);
    await new Promise(resolve => setTimeout(resolve, 700));
    checks.offlineWaits = !sawText;
    Object.defineProperty(Navigator.prototype, "onLine", online);
    changing.setLyrics([{...song[0], words: "stuck 歌詞歌詞歌詞歌詞"}]);
    await new Promise(resolve => setTimeout(resolve, 3300));
    checks.stuck = shown();
    watcher.disconnect();
    changing.destroy();
    let resolveTheme;
    const late = new Promise(resolve => { resolveTheme = resolve; });
    await core.load(undefined, {
      fonts: [{url: "test:default"}],
      subsets: text => text.includes("壊") ? ["damaged"] : [],
      readSubset: async () => new Uint8Array(64),
      themeFonts: {fontOrigins: [cdn]},
      readThemeFont: async url => {
        if (url === cdn + "/late") return late;
        if (url === cdn + "/damaged") return new Uint8Array([0, 1, 0, 0, ...new Array(60).fill(7)]);
        throw new Error("offline");
      },
    });
    const themed = make();
    const bundled = count => themed.renderer.fontCount === count &&
      !themed.renderer.container.hasAttribute("data-waiting-for-fonts") &&
      getComputedStyle(themed.renderer.canvas).visibility === "visible";
    themed.setTheme(face("gone") + family);
    themed.setLyrics(song);
    await drawn(themed.renderer);
    themed.setLyrics([{...song[0], words: "second"}]);
    await wait(8);
    checks.themeFailed = bundled(1);
    themed.setTheme(face("damaged") + family);
    await wait(8);
    checks.themeDamaged = bundled(1);
    themed.setTheme(face("late") + family);
    themed.setLyrics([{...song[0], words: "third"}]);
    await new Promise(resolve => setTimeout(resolve, 1200));
    checks.themeSlow = bundled(1);
    resolveTheme(bytes);
    await wait(8);
    checks.themeArrived = bundled(2);
    core.injectTranslation(document, themed.lines[0].lyricElement, "壊", "ja");
    await wait(8);
    checks.themeKept = bundled(2);
    themed.destroy();
    await core.load(undefined, {
      fonts: [{url: "test:default"}, {url: "test:gone", family: "Wave"}],
      subsets: () => [],
      readSubset: () => Promise.reject(new Error("offline")),
    });
    const catalog = make();
    catalog.setTheme(family);
    catalog.setLyrics(song);
    await new Promise(resolve => setTimeout(resolve, 1300));
    checks.familyFailed = catalog.renderer.fontCount === 1 && catalog.renderer.stats().drawnFrames > 0;
    catalog.destroy();
    const bareHost = readSubset => ({
      fonts: [],
      subsets: text => ["good", "missing", "stuck"].filter(id => text.includes(id)).map(id => readSubset ? id : id === "good" ? "test:default" : "test:gone"),
      readSubset,
    });
    await core.load(undefined, bareHost());
    const partial = make();
    partial.setLyrics([{...song[0], words: "good missing"}]);
    await new Promise(resolve => setTimeout(resolve, 1300));
    checks.partial = partial.renderer.fontCount === 1 && partial.renderer.stats().drawnFrames > 0;
    partial.destroy();
    await core.load(undefined, bareHost(async id => {
      if (id === "good") return bytes;
      if (id === "stuck") return new Promise(() => {});
      throw new Error("offline");
    }));
    const empty = make();
    const text = () => empty.renderer.container.hasAttribute("data-waiting-for-fonts");
    empty.setLyrics([{...song[0], words: "good"}]);
    await drawn(empty.renderer);
    empty.setLyrics([{...song[0], words: "missing"}]);
    await new Promise(resolve => setTimeout(resolve, 3000));
    checks.noFontWaits = !text();
    await new Promise(resolve => setTimeout(resolve, 1500));
    checks.noFont = text();
    empty.setLyrics([{...song[0], words: "stuck"}]);
    await wait(8);
    checks.oldSongHidden = !text() && getComputedStyle(empty.renderer.canvas).visibility === "hidden";
    empty.destroy();
    await core.load(undefined, {
      fonts: [{url: "test:default"}],
      subsets: text => text.includes("訳") ? ["stuck"] : text.includes("late") ? ["late"] : [],
      readSubset: async id => {
        await new Promise(resolve => setTimeout(resolve, id === "late" ? 3600 : 60000));
        return bytes;
      },
    });
    const upgraded = make();
    upgraded.setLyrics([{...song[0], words: "late"}]);
    core.injectTranslation(document, upgraded.lines[0].lyricElement, "訳", "ja");
    await new Promise(resolve => setTimeout(resolve, 3300));
    const early = upgraded.renderer.fontCount;
    await new Promise(resolve => setTimeout(resolve, 900));
    checks.songFontArrives = early === 1 && upgraded.renderer.fontCount === 2;
    upgraded.destroy();
    let resolveRescue;
    const rescue = new Promise(resolve => { resolveRescue = resolve; });
    await core.load(undefined, {
      fonts: [{url: "test:gone"}],
      readSubset: () => Promise.reject(new Error("offline")),
      themeFonts: {fontOrigins: [cdn]},
      readThemeFont: () => rescue,
    });
    const rescued = make();
    rescued.setTheme(face("rescue") + family);
    rescued.setLyrics(song);
    await new Promise(resolve => setTimeout(resolve, 4500));
    const sawTranscript = rescued.renderer.container.hasAttribute("data-waiting-for-fonts");
    resolveRescue(bytes);
    await wait(8);
    checks.themeRescues = sawTranscript && rescued.renderer.fontCount === 1 && !rescued.renderer.container.hasAttribute("data-waiting-for-fonts");
    rescued.destroy();
    for (const readSubset of [undefined, () => Promise.reject(new Error("offline"))]) {
      await core.load(undefined, { fonts: [{url: "test:default"}, {url: "test:family", family: "Wave"}], subsets: () => [], readSubset });
      const direct = make();
      const counts = [];
      direct.setTheme(family);
      const proto = Renderer.prototype, original = proto.setFonts;
      proto.setFonts = function(files, ...rest) { counts.push(files.length); return original.call(this, files, ...rest); };
      direct.setLyrics(song);
      await new Promise(resolve => setTimeout(resolve, 500));
      proto.setFonts = original;
      checks["noFlash" + (readSubset ? " readSubset" : "")] = counts.join() === "2";
      direct.destroy();
    }
    window.fetch = request;
    return checks;
`);
