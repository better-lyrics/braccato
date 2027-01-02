// Any change of picture blends from what is on screen, in both background renderers.
import { runReport } from "./harness";

// 0.6 s of red, then 0.6 s of blue.
const CLIP =
  "GkXfo59ChoEBQveBAULygQRC84EIQoKEd2VibUKHgQJChYECGFOAZwEAAAAAAATwEU2bdLpNu4tTq4QVSalmU6yBoU27i1OrhBZUrmtTrIHWTbuMU6uEElTDZ1OsggEjTbuMU6uEHFO7a1OsggSi7AEAAAAAAABZAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAVSalmsCrXsYMPQkBNgIxMYXZmNjIuMy4xMDBXQYxMYXZmNjIuMy4xMDBEiYhAksAAAAAAABZUrmvIrgEAAAAAAAA/14EBc8WIdp17PH75v4GcgQAitZyDdW5kiIEAhoVWX1ZQOIOBASPjg4QC+vCA4JCwgUC6gUCagQJVsIRVuYEBElTDZ/tzc59jwIBnyJlFo4dFTkNPREVSRIeMTGF2ZjYyLjMuMTAwc3PWY8CLY8WIdp17PH75v4FnyKFFo4dFTkNPREVSRIeUTGF2YzYyLjExLjEwMCBsaWJ2cHhnyKFFo4hEVVJBVElPTkSHkzAwOjAwOjAxLjIwMDAwMDAwMAAfQ7Z1QvnngQCjxIEAAIDQAwCdASpAAEAAAEcIhYWIhYSIAgICdaoD+AP6AgcaRkYBcMdIS8QA/v1u8//jmTcwxP+Obf/xYTwOKMj/8VEAo5aBADIA0QEAARAQABgAGFgv9AAIjoAAo5aBAGQA0QEAARAQABgAGFgv9AAIjoAAo5aBAJYA0QEAARAQABgAGFgv9AAIjoAAo5aBAMgA0QEAARAQABgAGFgv9AAIjoAAo5aBAPoA0QEAARAQABgAGFgv9AAIjoAAo8SBASyA0AMAnQEqQABAAABHCIWFiIWEiAICAnWqA/gD+gIHGkZGAXDHSEvEAP79bvP/45k3MMT/jm3/8WE8DijI//FRAKOWgQFeANEBAAEQEAAYABhYL/QACI6AAKOWgQGQANEBAAEQEAAYABhYL/QACI6AAKOWgQHCANEBAAEQEAAYABhYL/QACI6AAKOWgQH0ANEBAAEQEAAYABhYL/QACI6AAKOWgQImANEBAAEQEAAYABhYL/QACI6AAKPDgQJYgJADAJ0BKkAAQAAARwiFhYiFhIgCAgJ1qgP4AgboQVwx0hMAVVgA/v9NEv/8WFfxYV/FhX/xYV/8/M7txfzmAKOWgQKKANEBAAEQEAAYABhYL/QACI6AAKOWgQK8ANEBAAEQEAAYABhYL/QACI6AAKOWgQLuANEBAAEQEAAYABhYL/QACI6AAKOWgQMgANEBAAEQEAAYABhYL/QACI6AAKOWgQNSANEBAAEQEAAYABhYL/QACI6AAKPDgQOEgJADAJ0BKkAAQAAARwiFhYiFhIgCAgJ1qgP4AgboQVwx0hMAVVgA/v9NEv/8WFfxYV/FhX/xYV/8/M7txfzmAKOWgQO2ANEBAAEQEAAYABhYL/QACI6AAKOWgQPoANEBAAEQEAAYABhYL/QACI6AAKOWgQQaANEBAAEQEAAYABhYL/QACI6AAKOWgQRMANEBAAEQEAAYABhYL/QACI6AAKOWgQR+ANEBAAEQEAAYABhYL/QACI6AABxTu2vJu4+zgQC3iveBAfGCAaPwgQO7kLOCASy3iveBAfGCAaPwgcG7kbOCAli3i/eBAfGCAaPwggF/u5GzggOEt4v3gQHxggGj8IICPA==";

runReport(`
  const { load } = await import("/js/renderer.js");
  const { createBackground, backgroundMotion } = await import("/dist/background.js");
  const { createWebGLBackground } = await import("/dist/background-gl.js");
  const cover = color => {
    const art = document.createElement("canvas");
    art.width = art.height = 64;
    const ctx = art.getContext("2d");
    ctx.fillStyle = color;
    ctx.fillRect(0, 0, 64, 64);
    return art;
  };
  const sleep = ms => new Promise(done => setTimeout(done, ms));
  const clip = async (at = 0) => {
    const video = document.createElement("video");
    video.muted = true;
    video.src = "data:video/webm;base64,${CLIP}";
    video.currentTime = at;
    await new Promise(done => { video.oncanplaythrough = done; });
    return video;
  };
  // A canvas can only be read in the task that drew it, so look right after every animation callback.
  let drawn;
  const frame = window.requestAnimationFrame;
  window.requestAnimationFrame = callback => frame(now => {
    callback(now);
    drawn?.();
  });
  const report = {};
  const kinds = { WebGL2: (canvas, options) => createWebGLBackground(canvas, options) };
  if (navigator.gpu) kinds.WebGPU = (canvas, options) => createBackground(load.acquireBackground, canvas, options);
  for (const [kind, create] of Object.entries(kinds)) {
    let error;
    const read = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
    const row = canvas => {
      read.clearRect(0, 0, canvas.width, canvas.height);
      read.drawImage(canvas, 0, 0);
      return read.getImageData(0, canvas.height / 2, canvas.width, 1).data;
    };
    // Records the middle of every picture drawn while something happens.
    const during = async (canvas, ms, act) => {
      const seen = [];
      drawn = () => {
        const middle = 4 * (canvas.width / 2);
        const [r, g, b, a] = row(canvas).slice(middle, middle + 4);
        // WebGL2 reads as opaque black where nothing was drawn.
        if (kind === "WebGPU" ? a : r + g + b) seen.push([r, g, b]);
      };
      act?.();
      await sleep(ms);
      drawn = undefined;
      if (error) throw error;
      return seen.length ? seen : [[0, 0, 0]];
    };
    const jump = seen => Math.max(...seen.slice(1).map((c, i) => Math.max(...c.map((v, k) => Math.abs(v - seen[i][k])))));
    const summary = seen => seen.length + " frames, biggest step " + jump(seen) + ", " + seen[0] + " to " + seen.at(-1);
    const show = async (first, overrides = {}, playback) => {
      const canvas = document.createElement("canvas");
      mount.append(canvas);
      const background = await create(canvas, {
        palette: overrides.palette,
        overrides: { kawarpAnimationSpeed: 0, videoAnimationSpeed: 0, kawarpDithering: 0, videoDithering: 0,
          kawarpTransitionDuration: 700, autoDimBrightArtwork: false, ...overrides },
        onError: e => { error = e; },
      });
      background.setSource(first, playback);
      await sleep(300);
      return { canvas, background, end: () => { background.destroy(); canvas.remove(); } };
    };
    {
      const { canvas, background, end } = await show(cover("lime"), { kawarpTransitionDuration: 1100, videoFrameRate: 24 });
      const video = await clip();
      const seen = await during(canvas, 950, () => { background.setSource(video); video.play(); });
      const [r, , b] = seen.at(-1);
      report[kind + ": a video with a frame rate limit plays on while it fades in (" + summary(seen) + ")"] = b > r;
      end();
    }
    // A blend mixes light, so its first steps are the largest on screen: below 50 of 188 for one of
    // 700 ms at 30 frames a second, and below 90 for a seek's 250 ms. A cut is all 188.
    const smooth = (seen, most = 70) => seen.length > 4 && jump(seen) < most;
    const is = (c, channel) => c[channel] > 120 && c.every((v, i) => i === channel || v < 40);
    const expect = (name, ok, seen) => { report[kind + ": " + name + (seen ? " (" + summary(seen) + ")" : "")] = ok; };

    const paused = document.createElement("video");
    let view = await show(cover("red"), {}, paused);
    let seen = await during(view.canvas, 1000, () => view.background.setSource(cover("blue"), paused));
    expect("a new cover blends in while the player is paused", smooth(seen) && is(seen.at(-1), 2), seen);

    let video = await clip(0.7);
    seen = await during(view.canvas, 1000, () => view.background.setSource(cover("lime"), paused));
    seen = await during(view.canvas, 800, () => view.background.setSource(video));
    expect("a cover blends into a paused video", smooth(seen) && is(seen.at(-1), 2), seen);

    seen = await during(view.canvas, 1150, async () => {
      video.removeAttribute("src");
      video.load();
      await sleep(150);
      view.background.setSource(cover("red"));
    });
    expect("a video that is gone blends into the next cover", smooth(seen) && is(seen[0], 2) && is(seen.at(-1), 0), seen);

    video = await clip();
    video.loop = true;
    await video.play();
    seen = await during(view.canvas, 350, () => view.background.setSource(video));
    expect("a cover blends into a playing video", smooth(seen) && view.canvas.style.opacity === "1", seen);
    // Red to blue is a cut in the video itself, which only the smoothing softens.
    await sleep(600);
    seen = await during(view.canvas, 2500);
    expect("a loop that starts over keeps the picture", seen.every(c => c[0] + c[2] > 100) && jump(seen) < 125 && seen.some(c => c[0] > 150 && c[2] < 120) , seen);
    video.pause();
    if (kind === "WebGPU") {
      const { background } = view;
      const cached = background.metrics.textureBytes;
      const detach = () => shortenCacheTimeout(() => background.setSource(null));
      detach();
      background.setSource(video);
      await sleep(100);
      expect("returning to the same cover keeps its loop", background.metrics.textureBytes >= cached);
      detach();
      await sleep(100);
      expect("a discarded cover releases its loop", background.metrics.textureBytes < cached);
    }
    view.end();

    video = await clip(0.2);
    view = await show(video);
    seen = await during(view.canvas, 1000, () => { video.currentTime = 0.9; });
    expect("a seek while paused blends", smooth(seen, 95) && is(seen.at(-1), 2), seen);
    seen = await during(view.canvas, 1000, () => { video.src = video.src; video.currentTime = 0.1; });
    expect("another file in the same player blends", smooth(seen) && is(seen.at(-1), 0), seen);
    view.end();

    view = await show(cover("red"), { kawarpBrightness: 1, videoBrightness: 0.2 });
    video = await clip(0.2);
    seen = await during(view.canvas, 1000, () => view.background.setSource(video));
    expect("brightness blends between artwork and video", smooth(seen) && seen[0][0] > 240 && seen.at(-1)[0] < 140, seen);
    view.end();

    view = await show(cover("red"));
    seen = await during(view.canvas, 400, () => view.background.setOverrides({ kawarpBrightness: 1, autoDimBrightArtwork: false }));
    expect("other settings apply to the same canvas", seen.at(-1)[0] > 240 && view.canvas.style.opacity === "1", seen);
    view.background.setOverrides({ enabled: false });
    expect("turning it off hides the canvas", view.canvas.style.opacity === "0");
    view.background.setOverrides({});
    await sleep(200);
    expect("turning it on again shows the same source", view.canvas.style.opacity === "1");
    view.end();

    const waits = () => document.createElement("video");
    view = await show(cover("red"), { kawarpBlurPasses: 30, videoBlurPasses: 4, videoOpacity: 0.3, kawarpAnimationSpeed: 1, videoAnimationSpeed: 1 });
    seen = await during(view.canvas, 300, () => { view.background.setSource(waits()); view.background.setSource(waits()); });
    expect("other blur and opacity wait for the video's first frame", seen.every(c => is(c, 0)) && view.canvas.style.opacity === "1", seen);
    view.end();

    video = await clip(0.7);
    view = await show(cover("red"), { videoColorResponse: 0 });
    seen = await during(view.canvas, 1200, () => { video.currentTime = 0.9; view.background.setSource(video); });
    expect("a cover blends into a video that is seeking", smooth(seen) && is(seen.at(-1), 2), seen);
    video.loop = true;
    seen = await during(view.canvas, 1000, () => { video.currentTime = 0.1; });
    seen = await during(view.canvas, 100, () => { view.canvas.width -= 2; view.background.resize?.(); view.background.setOverrides({}); });
    expect("a paused loop follows a seek to its start", is(seen.at(-1), 0), seen);
    view.end();

    view = await show(cover("red"));
    view.background.setOverrides({ videoSampleWidth: 100, kawarpAnimationSpeed: 0, kawarpDithering: 0, kawarpTransitionDuration: 700, autoDimBrightArtwork: false });
    await sleep(100);
    seen = await during(view.canvas, 900, () => view.background.setSource(cover("#fe0000")));
    expect("another sample size leaves the picture", seen.every(c => is(c, 0)), seen);
    view.end();

    view = await show(cover("red"), { palette: true, videoEnabled: false });
    view.background.setSource(waits());
    await sleep(50);
    seen = await during(view.canvas, 300, () => view.background.setSource(cover("blue")));
    expect("a cover from before the background was off does not come back", seen.every(c => is(c, 2)), seen);
    view.end();

    view = await show(cover("red"), { backgroundFrameRate: 10 });
    seen = await during(view.canvas, 1100, () => view.background.setSource(cover("blue")));
    expect("a low frame rate does not slow a blend down", is(seen.at(-1), 2), seen);
    view.end();

    view = await show(cover("white"), { kawarpBrightness: 1 });
    seen = await during(view.canvas, 500, () => view.background.setOverrides({ kawarpAnimationSpeed: 0, kawarpDithering: 0,
      kawarpBrightness: 1, autoDimBrightArtwork: true, autoDimStrength: 1, videoBrightnessTransition: 400 }));
    expect("turning on dimming eases in", smooth(seen, 90) && seen[0][0] > 150 && seen.at(-1)[0] < 70, seen);
    view.end();

    const halves = cover("red");
    halves.getContext("2d").fillStyle = "blue";
    halves.getContext("2d").fillRect(0, 0, 24, 64);
    const moving = { kawarpAnimationSpeed: 4, kawarpDithering: 0, kawarpBlurPasses: 2 };
    view = await show(halves, moving);
    const drag = setInterval(() => view.background.setOverrides(moving), 8);
    seen = await during(view.canvas, 1200);
    clearInterval(drag);
    expect("motion goes on while settings change", new Set(seen.map(String)).size > 5, seen);
    view.end();

    const bright = cover("white");
    const film = waits();
    film.muted = true;
    film.srcObject = bright.captureStream(24);
    const playing = film.play();
    bright.getContext("2d").fillRect(0, 0, 64, 64);
    await playing;
    await sleep(200);
    film.pause();
    const dims = videoDimStrength => ({ videoAnimationSpeed: 0, videoDithering: 0, videoBrightness: 1, autoDimBrightArtwork: true, videoDimStrength });
    view = await show(film, dims(1));
    await sleep(700);
    const settled = (await during(view.canvas, 100, () => view.background.setOverrides(dims(1)))).at(-1);
    view.background.setOverrides(dims(0.1));
    await sleep(500);
    for (const strength of [0.2, 0.4, 0.6, 0.8, 1]) {
      view.background.setOverrides(dims(strength));
      await sleep(30);
    }
    await sleep(500);
    seen = await during(view.canvas, 100, () => view.background.setOverrides(dims(1)));
    expect("dimming follows a slider while the video is paused (" + settled + ")", Math.abs(seen[0][0] - settled[0]) < 6 && settled[0] < 150, seen);
    view.end();

    const dimming = { autoDimBrightArtwork: true, kawarpBrightness: 1, autoDimStrength: 1 };
    const canvas = document.createElement("canvas");
    mount.append(canvas);
    const background = await create(canvas, { overrides: { kawarpAnimationSpeed: 0, kawarpDithering: 0, ...dimming }, onError: e => { error = e; } });
    seen = (await during(canvas, 500, () => background.setSource(cover("white")))).filter(c => c[0]);
    expect("a first bright cover starts out dimmed", seen.length > 2 && seen.every(c => Math.abs(c[0] - seen.at(-1)[0]) < 6), seen);
    seen = await during(canvas, 500, () => background.setSource(cover("#fefefe")));
    expect("dimming stays through a change of cover", seen.every(c => Math.abs(c[0] - seen[0][0]) < 6), seen);
    background.destroy();
    canvas.remove();

    const ring = cover("black");
    const ctx = ring.getContext("2d");
    ctx.fillStyle = "red";
    ctx.fillRect(16, 0, 32, 64);
    let zoom = 0;
    view = await show(ring, { audioResponsive: true, kawarpAudioScaleBoost: 10, kawarpBlurPasses: 0, kawarpWarpIntensity: 0 });
    view.end();
    const zoomed = document.createElement("canvas");
    mount.append(zoomed);
    const beating = await create(zoomed, { overrides: { audioResponsive: true, kawarpAudioScaleBoost: 10, kawarpBlurPasses: 0,
      kawarpWarpIntensity: 0, kawarpDithering: 0 }, beat: () => ({ speed: 0, zoom }), onError: e => { error = e; } });
    beating.setSource(ring);
    const width = async () => {
      let lit = 0;
      drawn = () => {
        const pixels = row(zoomed);
        let count = 0;
        for (let i = 0; i < pixels.length; i += 4) count += pixels[i] > 60;
        lit = count || lit;
      };
      await sleep(80);
      drawn = undefined;
      return lit;
    };
    await sleep(200);
    const rest = await width();
    zoom = 1;
    await sleep(300);
    const wide = await width();
    zoom = 0;
    await sleep(900);
    const back = await width();
    expect("a hit zooms the picture and lets go (" + [rest, wide, back] + ")", wide > rest * 1.05 && Math.abs(back - rest) <= 2);
    beating.destroy();
    zoomed.remove();
  }

  const config = { speed: 1, beatSpeed: 4, reactive: true, attack: 0.5, release: 0.12 };
  const motion = backgroundMotion(() => ({ speed: 0, zoom: 1 }));
  const speeds = [];
  for (let i = 0; i < 5; i++) speeds.push(motion.advance(config, i * 16, 16, true, false));
  report["zoom alone leaves the speed"] = speeds.every(v => v === 1) && motion.zoom > 0.9;
  for (let i = 0; i < 400; i++) speeds.push(motion.advance(config, i * 16, 16, false, false));
  report["a pause glides to a stop"] = speeds.slice(5).every((v, i, all) => !i || (v <= all[i - 1] && all[i - 1] - v < 0.05)) && speeds.at(-1) === 0 && motion.zoom === 0;
  return report;
`);
