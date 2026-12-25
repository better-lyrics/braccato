// The lyrics and the background start with pipelines from the asynchronous calls, whatever a theme asks
// for. A theme that changes on screen has its own at once. A compile that fails ends on a new device or
// on WebGL2, and commands that the browser refuses on the regular encoder.
import { runReport } from "./harness";

runReport(`
    const core = await import("/js/renderer.js");
    const { createBackground } = await import("/dist/background.js");
    const media = window.matchMedia;
    const high = Object.assign(new EventTarget(), { matches: false });
    window.matchMedia = q => q === "(dynamic-range: high)" ? high : media.call(window, q);
    const device = GPUDevice.prototype, original = {};
    // Whatever makes one at once, and how to treat the asynchronous calls: hold them back or refuse.
    const blocking = [], ready = [];
    let held = null, refuse = 0;
    for (const kind of ["Render", "Compute"]) {
      const now = "create" + kind + "Pipeline", later = now + "Async";
      original[now] = device[now];
      original[later] = device[later];
      device[now] = function(descriptor) {
        blocking.push(descriptor.label);
        return original[now].call(this, descriptor);
      };
      device[later] = async function(descriptor) {
        const label = descriptor.label;
        if (refuse) {
          refuse--;
          throw new GPUPipelineError("refused", { reason: "internal" });
        }
        const pipeline = await original[later].call(this, descriptor);
        if (held) await held.promise;
        ready.push(label);
        return pipeline;
      };
    }
    const hold = () => {
      held = Promise.withResolvers();
      return () => { held.resolve(); held = null; };
    };
    const until = async condition => {
      for (let i = 0; i < 600 && !condition(); i++) await wait();
      if (!condition()) throw new Error("timed out waiting for " + condition);
    };
    const still = (name, value) => [{ offset: "from, to", values: { [name]: value } }];
    const program = values => ({ sync: "richsync", playing: false, host: { root: 16, mode: "scroll" }, rules: [{
      conditions: [],
      values: { "--blyrics-font-size": "48px", "--blyrics-line-blur": "0", ...values },
      keyframes: { turn: still("--paint-rotate", "30") },
    }] });
    const themes = {
      "plain text": {},
      "a wide glow": { "--blyrics-highlight-glow-radius-from": "16px", "--blyrics-highlight-glow-radius-to": "16px" },
      "blurred lines": { "--blyrics-line-blur": "0 3px 4px" },
      "boxes": { "--blyrics-line-bg-color": "rgba(49,65,85,.58)", "--blyrics-line-border-radius": "8px" },
      "a gradient": { "--blyrics-backdrop": "linear-gradient(180deg, #213344 0%, #161115 100%)" },
      "a lit edge": { "--blyrics-edge-color": "#f80" },
      "blended weights": {
        "--blyrics-font-weight-stages": "3", "--blyrics-word-pulse-weight": "330", "--blyrics-font-weight": "450",
      },
      "turned letters": { "--blyrics-letter-animation": "turn" },
    };
    const lyrics = Array.from({ length: 30 }, (_, i) => {
      const part = { words: "Line number " + i, startTimeMs: i * 4000, durationMs: 4000 };
      return { ...part, parts: [part] };
    });
    const open = values => {
      const view = new Renderer(mount);
      view.setFonts([window.fixtureFont]);
      view.setProgram("", program(values));
      view.setLyrics(lyrics, {});
      view.setTime(1, false);
      return view;
    };
    const start = async values => {
      const view = open(values);
      await until(() => view.stats().drawnFrames);
      return view;
    };
    const stop = view => { view.destroy(); view.free(); };
    const same = (a, b) => a.length === b.length && a.every((x, i) => Math.abs(x - b[i]) <= 1);
    const report = {};
    try {
      // Those that a theme changes. The rest of the pipelines do for every theme.
      const changes = { "turned letters": ["quads onto the canvas", "quads into the atlas"] };
      let view = await start({});
      report["the first lyrics wait for every pipeline"] = ready.includes("text onto the canvas") && ready.includes("glow");
      for (const [name, values] of Object.entries(themes)) {
        // A theme that changes on screen makes only what it needs, each once, and is drawn right away.
        const before = blocking.length;
        view.setProgram("", program(values));
        view.setTime(2, false);
        const drawn = pixels(view).some(x => x), made = blocking.slice(before);
        report["changing to " + name + " draws in the same frame" + (made.length ? ", with " + made : "")] =
          drawn && made.join() === (changes[name] ?? []).join();
        view.setProgram("", program({}));
        pixels(view);
      }
      // Cues of a song's intensity blend weights, whatever the theme.
      const switched = blocking.length;
      const cued = lyrics.map(line => ({ ...line, parts: [{ ...line.parts[0], expression: { intensity: [[0, 0], [1, 1]] } }] }));
      for (const song of [cued, lyrics]) {
        view.setLyrics(song, { songKey: song === cued ? "cued" : "plain" });
        view.setTime(2, false);
        pixels(view);
      }
      report["nor does a song with cues of intensity need any made"] = blocking.length === switched;
      stop(view);
      for (const [name, values] of Object.entries(themes)) {
        const before = blocking.length;
        view = await start(values);
        for (const range of [false, true]) {
          high.matches = range;
          high.dispatchEvent(new Event("change"));
          view.setProgram("", program(values));
          const drawn = view.stats().drawnFrames;
          for (const time of [1.5, 2, 9, 100]) {
            view.setTime(time, false);
            await wait(12);
          }
          await until(() => view.stats().drawnFrames > drawn);
        }
        high.matches = false;
        high.dispatchEvent(new Event("change"));
        stop(view);
        const made = blocking.slice(before);
        report["no pipeline is made at once for " + name + (made.length ? ": " + made : "")] = !made.length;
      }

      // The fonts can come long after the device.
      const early = blocking.length;
      view = new Renderer(mount);
      view.setProgram("", program(themes["turned letters"]));
      view.setLyrics(lyrics, {});
      view.setTime(1, false);
      await wait(60);
      view.setFonts([window.fixtureFont]);
      await until(() => view.stats().drawnFrames);
      report["nor when the fonts arrive after the device"] = blocking.length === early;
      stop(view);

      // The theme can change while the first pipelines are compiled.
      const release = hold();
      view = open({});
      await wait(20);
      view.setProgram("", program(themes["turned letters"]));
      await wait(5);
      report["nothing is drawn until the pipelines are there"] = !view.stats().drawnFrames;
      release();
      await until(() => view.stats().drawnFrames);
      view.setTime(2, false);
      const late = pixels(view);
      stop(view);
      view = await start(themes["turned letters"]);
      view.setTime(2, false);
      const turned = pixels(view);
      report["a theme set in the meantime is drawn as usual"] = same(late, turned);

      // A browser says only later that it does not take the commands. The regular encoder does it all again.
      const bindGroup = GPURenderPassEncoder.prototype.setBindGroup;
      let refused = 0;
      GPURenderPassEncoder.prototype.setBindGroup = function(...group) {
        if (!new Error().stack.includes("commands.js")) return bindGroup.apply(this, group);
        refused++;
      };
      view.setLyrics(lyrics.map(line => ({ ...line, words: line.words + "!", parts: undefined })), { songKey: "other" });
      view.setTime(2, false);
      await wait(20);
      const attempts = refused;
      view.setTime(2.1, false);
      await wait(5);
      view.setTime(2, false);
      const again = pixels(view);
      report["commands that the browser refuses are given up"] = attempts > 0 && refused === attempts && !!gpuErrors.length;
      gpuErrors.length = 0;
      GPURenderPassEncoder.prototype.setBindGroup = bindGroup;
      stop(view);
      view = await start(themes["turned letters"]);
      view.setLyrics(lyrics.map(line => ({ ...line, words: line.words + "!", parts: undefined })), { songKey: "other" });
      view.setTime(2, false);
      await wait(20);
      report["and their picture is drawn without them"] = same(pixels(view), again);
      stop(view);

      const backends = [];
      mount.addEventListener("braccato:backend", event => backends.push(event.detail.backend));
      const create = async refusals => {
        refuse = refusals;
        backends.length = 0;
        const lyricsView = core.createLyricsRenderer({ document, window, mount });
        lyricsView.setLyrics(lyrics, {});
        lyricsView.tick(2, { isPlaying: false });
        await until(() => lyricsView.renderer.stats().drawnFrames);
        refuse = 0;
        lyricsView.destroy();
        return backends.join();
      };
      report["one refused pipeline at the start is tried again"] = await create(1) === "webgpu";
      report["with all of them refused WebGL2 draws the lyrics"] = await create(Infinity) === "webgl2";

      const cover = document.createElement("canvas");
      cover.width = cover.height = 64;
      cover.getContext("2d").fillRect(0, 0, 64, 64);
      for (const palette of [false, true]) {
        const before = blocking.length, canvas = document.createElement("canvas");
        mount.append(canvas);
        let error;
        const background = await createBackground(core.load.acquireBackground, canvas, {
          palette, hdr: true, onError: e => { error = e },
        });
        background.setSource(cover);
        await until(() => error || background.metrics.presentations > 1);
        // Moved to another display, the canvas can change its size with the range.
        const release = hold();
        high.matches = true;
        high.dispatchEvent(new Event("change"));
        canvas.width += 40;
        background.resize();
        const kept = background.metrics.presentations;
        await until(() => error || background.metrics.presentations > kept);
        report["a background" + (palette ? " with a palette" : "") + " is drawn at a new size while the display changes"] =
          !error && canvas.dataset.range === "sdr";
        release();
        for (const range of ["hdr", "sdr"]) {
          high.matches = range === "hdr";
          high.dispatchEvent(new Event("change"));
          await until(() => error || canvas.dataset.range === range);
          const shown = background.metrics.presentations;
          background.resize();
          await until(() => error || background.metrics.presentations > shown);
        }
        background.destroy();
        canvas.remove();
        if (error) throw error;
        report["no pipeline of a background" + (palette ? " with a palette" : "") + " is made at once"] = blocking.length === before;
      }
      return report;
    } finally {
      window.matchMedia = media;
      Object.assign(device, original);
    }
`);
