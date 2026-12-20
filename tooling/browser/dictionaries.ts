import { runReport } from "./harness";

runReport(`
    const api = await import("/js/renderer.js");
    const requests = [], errors = [];
    const fetchFile = window.fetch;
    let release;
    const pending = new Promise(resolve => { release = resolve });
    window.fetch = async (url, options) => {
      const file = String(url).split("/").pop();
      if (file.endsWith(".bin")) {
        requests.push(file);
        if (file === "cjdict.bin") await pending;
        if (file === "thaidict.bin" && requests.filter(x => x === file).length === 1) {
          return new Response(new Uint8Array(100));
        }
      }
      return fetchFile(url, options);
    };
    await api.load(undefined, { fonts: [], onError: error => errors.push(error) });
    const make = () => api.createLyricsRenderer({ document, window, mount });
    const view = make();
    const set = (host, words) => host.setLyrics([{ words, startTimeMs: 0, durationMs: 3000 }]);
    const loaded = (host, text) => !host.renderer.missingDictionaries(text).length;
    const until = async test => {
      for (let i = 0; i < 150 && !test(); i++) await wait();
      return test();
    };
    set(view, "English 한국어 노래");
    await wait(3);
    const checks = { spaces: requests.length === 0 };
    set(view, "朝の光");
    set(view, "简体中文");
    release();
    checks.sharedCJ = await until(() => loaded(view, "日本語と中文")) && requests.join() === "cjdict.bin";
    const mixed = "春天的阳光 ภาษาไทย";
    set(view, mixed);
    checks.corrupt = await until(() => errors.length === 1) && !loaded(view, mixed);
    await wait(3);
    set(view, mixed);
    checks.retry = await until(() => loaded(view, mixed));
    set(view, "ສະບາຍດີ សួស្តី မြန်မာ");
    checks.remaining = await until(() => loaded(view, "ລາວ ខ្មែរ မြန်မာ")) && requests.length === 6;
    view.destroy();
    const next = make();
    set(next, "日本語");
    checks.cached = await until(() => loaded(next, "日本語")) && requests.length === 6;
    next.destroy();
    window.fetch = fetchFile;
    return checks;
`);
